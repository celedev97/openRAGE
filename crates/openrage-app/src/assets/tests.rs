use std::collections::HashMap;

use super::paint::{Kinds, Paint, colour_for, parse_palette, parse_variations, pick};
use super::thumbs::{fit, opaque_bounds, relative_path};
use super::vehicles::{Found, model_name, parse_handling_meta, parse_vehicles_meta, stats, title};
use super::{Asset, Category, dlc_pack, enum_label, peds, props, vehicles, weapons};
use super::{GAMES, catalogue, game_of, supported_games, supports};

const VEHICLES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<CVehicleModelInfo__InitDataList>
  <residentTxd>vehshare</residentTxd>
  <InitDatas>
    <Item>
      <modelName>testcar</modelName>
      <txdName>testcar</txdName>
      <handlingId>TESTCAR</handlingId>
      <gameName>TESTCAR</gameName>
      <vehicleMakeName>TESTMAKE</vehicleMakeName>
      <type>VEHICLE_TYPE_CAR</type>
      <vehicleClass>VC_OFF_ROAD</vehicleClass>
      <wheelScale value="0.25" />
      <lodDistances content="float_array">
        10.0
        25.0
      </lodDistances>
      <txdRelationships><Item>x</Item></txdRelationships>
    </Item>
    <Item>
      <txdName>no model name</txdName>
    </Item>
  </InitDatas>
</CVehicleModelInfo__InitDataList>"#;

const HANDLING: &str = r#"<CHandlingData>
  <HandlingData>
    <Item type="CHandlingData">
      <handlingName>TestCar</handlingName>
      <fMass value="1800.000000" />
      <vecCentreOfMassOffset x="0.0" y="0.1" z="-0.2" />
      <nInitialDriveGears value="6" />
      <fInitialDriveMaxFlatVel value="160.6" />
      <SubHandlingData><Item type="NULL" /></SubHandlingData>
    </Item>
  </HandlingData>
</CHandlingData>"#;

fn found() -> Found {
    let mut texts = HashMap::new();
    texts.insert(rage_core::hash::joaat("testcar"), "Rover".to_owned());
    texts.insert(rage_core::hash::joaat("testmake"), "Acme".to_owned());
    let mut models = HashMap::new();
    models.insert("testcar".to_owned(), vec!["x64e.rpf/levels/gta5/vehicles.rpf/testcar.yft".to_owned()]);
    Found {
        metas: vec![("common.rpf/data/levels/gta5/vehicles.meta".into(), parse_vehicles_meta(VEHICLES))],
        handling: parse_handling_meta(HANDLING),
        models,
        texts,
        ..Found::default()
    }
}

#[test]
fn vehicles_meta_gives_simple_fields_of_entries_with_a_model_name() {
    let list = parse_vehicles_meta(VEHICLES);
    assert_eq!(list.len(), 1);
    let fields: HashMap<_, _> = list[0].iter().cloned().collect();
    assert_eq!(fields["modelName"], "testcar");
    assert_eq!(fields["wheelScale"], "0.25");
    assert_eq!(fields["lodDistances"], "10.0 25.0");
    assert!(!fields.contains_key("txdRelationships"));
}

#[test]
fn handling_is_found_by_its_name_in_upper_case() {
    let handling = parse_handling_meta(HANDLING);
    let fields: HashMap<_, _> = handling["TESTCAR"].iter().cloned().collect();
    assert_eq!(fields["fMass"], "1800.000000");
    assert_eq!(fields["vecCentreOfMassOffset"], "0.0, 0.1, -0.2");
    assert!(!fields.contains_key("SubHandlingData"));
}

#[test]
fn a_vehicle_brings_together_meta_handling_model_and_names() {
    let list = found().vehicles();
    assert_eq!(list.len(), 1);
    let v = &list[0];
    assert_eq!(v.name, "testcar");
    assert_eq!(v.title, "Acme Rover");
    assert_eq!(v.class, "off road");
    assert_eq!(v.kind, "car");
    assert_eq!(v.model_path.as_deref(), Some("x64e.rpf/levels/gta5/vehicles.rpf/testcar.yft"));
    assert_eq!(v.handling_value("nInitialDriveGears"), Some("6"));
    assert_eq!(v.field("txdName"), Some("testcar"));
    let s = stats(v);
    assert_eq!(s[0], ("speed", "161".to_owned(), "km/h"));
    assert_eq!(s[1], ("mass", "1800".to_owned(), "kg"));
}

#[test]
fn a_later_definition_replaces_an_earlier_one() {
    let mut f = found();
    let mut update = parse_vehicles_meta(VEHICLES);
    update[0].push(("plateType".into(), "VPT_FRONT_AND_BACK_PLATES".into()));
    f.metas.push(("update/update.rpf/vehicles.meta".into(), update));
    let list = f.vehicles();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].meta_path, "update/update.rpf/vehicles.meta");
    assert!(list[0].field("plateType").is_some());
}

#[test]
fn without_text_the_title_is_the_model_name() {
    let fields = parse_vehicles_meta(VEHICLES).remove(0);
    assert_eq!(title(&fields, &HashMap::new()), "testcar");
}

#[test]
fn model_names_skip_high_detail_models_and_tuning_parts() {
    assert_eq!(model_name("a.rpf/vehicles.rpf/Baller2.yft").as_deref(), Some("baller2"));
    assert_eq!(model_name("a.rpf/vehicles.rpf/baller2_hi.yft"), None);
    assert_eq!(model_name("a.rpf/vehicles.rpf/sultan_mods.rpf/sultan_hood_1.yft"), None);
    assert_eq!(model_name("a.rpf/vehicles.rpf/baller2.ytd"), None);
}

#[test]
fn enum_labels_lose_their_prefix() {
    assert_eq!(enum_label("VC_SPORT_CLASSIC", "VC_"), "sport classic");
    assert_eq!(enum_label("custom", "VC_"), "custom");
}

#[test]
fn categories_round_trip_through_their_key() {
    for c in [Category::Vehicles, Category::Weapons, Category::Peds, Category::Props] {
        assert_eq!(Category::from_key(c.key()), Some(c));
    }
    assert_eq!(relative_path("gta5", Category::Vehicles, "Adder"), std::path::Path::new("gta5/vehicles/adder.webp"));
}

#[test]
fn opaque_bounds_find_the_visible_pixels() {
    let mut rgba = vec![0u8; 4 * 4 * 4];
    for (x, y) in [(1, 1), (2, 3)] {
        rgba[(y * 4 + x) * 4 + 3] = 255;
    }
    assert_eq!(opaque_bounds(&rgba, 4, 4), Some((1, 1, 2, 3)));
    assert_eq!(opaque_bounds(&[0u8; 16], 2, 2), None);
}

#[test]
fn fitting_centres_the_model_and_keeps_its_colour() {
    // A 2×1 red bar in a 4×4 picture becomes a bar across a 10×6 picture.
    let mut rgba = vec![0u8; 4 * 4 * 4];
    for x in 1..3 {
        rgba[(4 + x) * 4..(4 + x) * 4 + 4].copy_from_slice(&[200, 10, 10, 255]);
    }
    let out = fit(&rgba, (4, 4), (10, 6), 1);
    assert_eq!(out.len(), 10 * 6 * 4);
    let px = |x: usize, y: usize| &out[(y * 10 + x) * 4..(y * 10 + x) * 4 + 4];
    assert_eq!(px(0, 0), [0, 0, 0, 0]);
    assert_eq!(px(5, 3)[3], 255);
    assert_eq!(px(5, 3)[0], 200);
    assert_eq!(fit(&[0u8; 16], (2, 2), (3, 3), 0), vec![0; 36]);
}

const CARCOLS: &str = r#"<CVehicleModelInfoVarGlobal>
 <Colors itemType="CVehicleModelColor">
  <Item><color value="0xFF080808" /><colorName>black</colorName></Item>
  <Item><color value="0xFFC00E1A" /><colorName>red</colorName></Item>
  <Item><color value="0xFF7F7F7F" /><colorName>grey</colorName></Item>
 </Colors>
</CVehicleModelInfoVarGlobal>"#;

const VARIATIONS: &str = r#"<CVehicleModelInfoVariation>
 <variationData itemType="CVehicleVariationData">
  <Item>
   <modelName>TestCar</modelName>
   <colors itemType="CVehicleModelColorIndices">
    <Item><indices>0 2 0 156 0 0</indices></Item>
    <Item><indices>1 0 0 156 0 0</indices></Item>
   </colors>
  </Item>
 </variationData>
</CVehicleModelInfoVariation>"#;

#[test]
fn the_palette_is_read_in_order() {
    assert_eq!(parse_palette(CARCOLS), vec![[8, 8, 8], [0xC0, 0x0E, 0x1A], [127, 127, 127]]);
    assert!(parse_palette("<CVehicleModelInfoVarGlobal><Kits /></CVehicleModelInfoVarGlobal>").is_empty());
}

#[test]
fn a_combination_that_is_not_black_is_picked() {
    let combos = &parse_variations(VARIATIONS)["testcar"];
    assert_eq!(combos[0], vec![0, 2, 0, 156, 0, 0]);
    let palette = parse_palette(CARCOLS);
    // Only the second has a primary colour that is not near black.
    for seed in [0, 1, 7] {
        let paint = pick(combos, &palette, seed).unwrap();
        assert_eq!((paint.primary, paint.secondary), ([0xC0, 0x0E, 0x1A], [8, 8, 8]));
        assert_eq!((paint.interior, paint.dashboard), (Some([8, 8, 8]), Some([8, 8, 8])));
    }
    // Grey before black, colour before grey.
    let grey_or_red = [vec![2, 0], vec![1, 0]];
    for seed in [0, 1] {
        assert_eq!(pick(&grey_or_red, &palette, seed).map(|p| p.primary), Some([0xC0, 0x0E, 0x1A]));
    }
    assert_eq!(pick(&[vec![0, 0], vec![2, 0]], &palette, 0).map(|p| p.primary), Some([127, 127, 127]));
    // All black: black it is.
    assert_eq!(pick(&[vec![0, 0]], &palette, 3).map(|p| p.primary), Some([8, 8, 8]));
    // Indices beyond the palette do not count.
    assert_eq!(pick(&[vec![9, 9]], &palette, 0), None);
}

#[test]
fn the_vehicle_gets_its_paint() {
    let mut f = found();
    f.palette = parse_palette(CARCOLS);
    f.variations = parse_variations(VARIATIONS);
    assert_eq!(f.vehicles()[0].paint.map(|p| p.primary), Some([0xC0, 0x0E, 0x1A]));
    let _ = Kinds { paint: 5.0, glass: 6.0 };
}

#[test]
fn shaders_take_the_colours_of_the_combination() {
    let paint =
        Paint { primary: [1, 1, 1], secondary: [2, 2, 2], wheels: None, interior: Some([3, 3, 3]), dashboard: None };
    assert_eq!(colour_for("vehicle_paint1_enveff", &paint), Some([1, 1, 1]));
    assert_eq!(colour_for("vehicle_paint3", &paint), Some([1, 1, 1]));
    assert_eq!(colour_for("gta_vehicle_paint1", &paint), Some([1, 1, 1]), "GTA IV");
    assert_eq!(colour_for("gta_vehicle_paint2", &paint), Some([2, 2, 2]));
    assert_eq!(colour_for("gta_vehicle_paint3", &paint), None);
    assert_eq!(colour_for("vehicle_paint2", &paint), Some([2, 2, 2]));
    assert_eq!(colour_for("vehicle_interior2", &paint), Some([3, 3, 3]));
    assert_eq!(colour_for("vehicle_dash_emissive", &paint), None);
    assert_eq!(colour_for("vehicle_tire", &paint), None);
}

#[test]
fn vehicle_dictionaries_are_found_in_vehicle_archives() {
    let base = "x64e.rpf/levels/gta5/vehicles.rpf/vehshare_worn.ytd";
    assert_eq!(vehicles::vehicle_dictionary(base).as_deref(), Some("vehshare_worn"));
    let dlc = "update/x64/dlcpacks/mpsecurity/dlc1.rpf/x64/levels/gta5/vehicles/mpsecurity.rpf/Reever.ytd";
    assert_eq!(vehicles::vehicle_dictionary(dlc).as_deref(), Some("reever"));
    assert_eq!(vehicles::vehicle_dictionary("x64e.rpf/levels/gta5/vehicles.rpf/reever+hi.ytd"), None);
    assert_eq!(vehicles::vehicle_dictionary("x64c.rpf/levels/gta5/props/prop.ytd"), None);
}

#[test]
fn txd_relationships_are_read_and_older_models_kept() {
    let xml = r#"<CVehicleModelInfo__InitDataList><txdRelationships>
        <Item><parent>vehicles_biker_shared</parent><child>Reever</child></Item>
        <Item><parent>vehshare</parent><child>vehicles_biker_shared</child></Item>
    </txdRelationships></CVehicleModelInfo__InitDataList>"#;
    let parents = vehicles::parse_txd_parents(xml);
    assert_eq!(parents.get("reever").map(String::as_str), Some("vehicles_biker_shared"));
    assert_eq!(parents.get("vehicles_biker_shared").map(String::as_str), Some("vehshare"));
    let mut f = found();
    f.models.get_mut("testcar").unwrap().insert(0, "old.rpf/testcar.yft".into());
    let v = &f.vehicles()[0];
    assert_eq!(v.model_path.as_deref(), Some("x64e.rpf/levels/gta5/vehicles.rpf/testcar.yft"));
    assert_eq!(v.older_models, ["old.rpf/testcar.yft"]);
}

#[test]
fn the_dlc_pack_is_the_folder_after_dlcpacks() {
    assert_eq!(
        dlc_pack("update/x64/dlcpacks/mpchristmas2017/dlc.rpf/common/data/levels/gta5/vehicles.meta"),
        Some("mpchristmas2017")
    );
    assert_eq!(dlc_pack("x64/DLCPacks/mpBiker/dlc.rpf/vehicles.meta"), Some("mpBiker"));
    assert_eq!(dlc_pack("common.rpf/data/levels/gta5/vehicles.meta"), None);
    assert_eq!(dlc_pack("update/update.rpf/common/data/levels/gta5/vehicles.meta"), None);
    assert_eq!(dlc_pack("x64/dlcpacks/"), None);
}

const WEAPONS: &str = r#"<CWeaponInfoBlob>
  <Infos>
    <Item>
      <Infos>
        <Item type="CWeaponInfo">
          <Name>WEAPON_TESTPISTOL</Name>
          <Model>W_PI_TestPistol</Model>
          <DamageType>BULLET</DamageType>
          <Group>GROUP_PISTOL</Group>
          <AmmoInfo ref="AMMO_PISTOL" />
          <ClipSize value="12" />
          <Damage value="26.000000" />
          <WeaponRange value="120.000000" />
          <HumanNameHash>WT_TESTPIST</HumanNameHash>
          <AttachPoints>
            <Item>
              <AttachBone>WAPClip</AttachBone>
              <Components>
                <Item><Name>COMPONENT_TESTPISTOL_CLIP_01</Name></Item>
                <Item><Name>COMPONENT_TESTPISTOL_CLIP_02</Name></Item>
              </Components>
            </Item>
          </AttachPoints>
        </Item>
        <Item type="CWeaponInfo">
          <Name>WEAPON_UNARMED</Name>
          <Model />
        </Item>
        <Item type="CAmmoInfo"><Name>AMMO_PISTOL</Name></Item>
      </Infos>
    </Item>
  </Infos>
</CWeaponInfoBlob>"#;

#[test]
fn weapons_meta_gives_weapon_infos_with_components() {
    let infos = weapons::parse_weapons_meta(WEAPONS);
    assert_eq!(infos.len(), 2);
    assert_eq!(infos[0].fields[0], ("Name".to_owned(), "WEAPON_TESTPISTOL".to_owned()));
    assert!(infos[0].fields.contains(&("AmmoInfo".to_owned(), "AMMO_PISTOL".to_owned())));
    assert_eq!(infos[0].components.len(), 2);
    assert_eq!(infos[0].components[1], ("COMPONENT_TESTPISTOL_CLIP_02".to_owned(), "WAPClip".to_owned()));
}

#[test]
fn a_weapon_needs_a_model_and_gets_its_name_and_numbers() {
    let infos = weapons::parse_weapons_meta(WEAPONS);
    let mut found = weapons::Found::default();
    found.texts.insert(rage_core::hash::joaat("wt_testpist"), "Test Pistol".to_owned());
    let path = "update/x64/dlcpacks/x/dlc.rpf/x64/models/cdimages/weapons.rpf/w_pi_testpistol.ydr";
    found.models.insert("w_pi_testpistol".to_owned(), vec![path.to_owned()]);
    let w = weapons::weapon(&infos[0], "common.rpf/data/ai/weapons.meta", &found).unwrap();
    assert_eq!((w.title.as_str(), w.class.as_str(), w.info.as_str()), ("Test Pistol", "pistol", "bullet"));
    assert_eq!(w.model_path.as_deref(), Some(path));
    assert_eq!(w.stats.iter().map(|s| s.0).collect::<Vec<_>>(), ["damage", "clip", "range"]);
    assert_eq!(w.extra.len(), 2);
    assert!(weapons::weapon(&infos[1], "", &found).is_none());
}

#[test]
fn vehicle_weapons_have_their_own_class_and_come_last() {
    let xml = WEAPONS.replace("WEAPON_UNARMED", "VEHICLE_WEAPON_BOMB").replace("<Model />", "<Model>w_bomb</Model>");
    let mut found = weapons::Found::default();
    found.metas.push(("weapons.meta".to_owned(), weapons::parse_weapons_meta(&xml)));
    let list = found.weapons();
    assert_eq!(list.iter().map(|w| w.class.as_str()).collect::<Vec<_>>(), ["pistol", weapons::VEHICLE]);
}

#[test]
fn weapon_files_and_models_are_recognised() {
    assert!(weapons::is_weapons_meta("weapons.meta"));
    assert!(weapons::is_weapons_meta("weaponheavypistol.meta"));
    assert!(weapons::is_weapons_meta("vehicleweapons_tampa3.meta"));
    assert!(!weapons::is_weapons_meta("weaponcomponents.meta"));
    assert!(!weapons::is_weapons_meta("weaponanimations.meta"));
    assert!(!weapons::is_weapons_meta("shop_weapon.meta"));
    let base = "x64e.rpf/models/cdimages/weapons.rpf/";
    assert_eq!(weapons::model_name(&format!("{base}W_PI_Pistol.ydr")).as_deref(), Some("w_pi_pistol"));
    assert_eq!(weapons::model_name(&format!("{base}w_pi_pistol_hi.ydr")), None);
    assert_eq!(weapons::model_name("x64e.rpf/levels/gta5/props/w_pi_pistol.ydr"), None);
}

const PEDS: &str = r#"<CPedModelInfo__InitDataList>
  <InitDatas>
    <Item>
      <Name>A_M_Y_Tester_01</Name>
      <Pedtype>hash_A49E591C</Pedtype>
      <HDDist value="3.000000" />
    </Item>
    <Item><PropsName>none</PropsName></Item>
  </InitDatas>
</CPedModelInfo__InitDataList>"#;

#[test]
fn peds_get_their_type_class_title_and_model() {
    let entries = peds::parse_peds_meta(PEDS);
    assert_eq!(entries.len(), 1);
    let mut found = peds::Found::default();
    let ydd = "x64v.rpf/models/cdimages/componentpeds_a_m_y.rpf/a_m_y_tester_01.ydd";
    found.dictionaries.insert("a_m_y_tester_01".to_owned(), vec![ydd.to_owned()]);
    found.fragments.insert("a_m_y_tester_01".to_owned(), vec!["x.yft".to_owned()]);
    let p = peds::ped(entries[0].clone(), "x64a.rpf/data/peds.ymt", &found);
    assert_eq!((p.title.as_str(), p.class.as_str(), p.info.as_str()), ("Tester 01", "ambient", "cop"));
    assert_eq!(p.model_path.as_deref(), Some(ydd));
}

#[test]
fn ped_names_read_well() {
    assert_eq!(peds::title("IG_AcidLabCook"), "Acid Lab Cook");
    assert_eq!(peds::title("CSB_BallasOG"), "Ballas OG");
    assert_eq!(peds::title("player_zero"), "Player Zero");
    assert_eq!(peds::title("a_c_boar"), "Boar");
    assert_eq!(peds::class("A_C_Boar"), "animal");
    assert_eq!(peds::class("csb_tonyprince"), "cutscene");
    assert_eq!(peds::class("Strange"), "other");
    assert_eq!(peds::ped_type("CIVFEMALE"), "civfemale");
    assert_eq!(peds::ped_type("hash_0CDC5452"), "player 0");
    assert_eq!(peds::ped_type("hash_12345678"), "hash 12345678");
}

const YTYP: &str = r#"<CMapTypes>
  <archetypes>
    <Item type="CBaseArchetypeDef">
      <lodDist value="100" />
      <bbMin x="-1.0" y="-0.5" z="0.0" />
      <bbMax x="1.0" y="0.5" z="2.25" />
      <name>hash_8A1EB560</name>
      <assetType>ASSET_TYPE_DRAWABLE</assetType>
    </Item>
    <Item type="CBaseArchetypeDef">
      <name>prop_test_sign</name>
    </Item>
    <Item type="CMloArchetypeDef">
      <name>v_test_interior</name>
    </Item>
  </archetypes>
</CMapTypes>"#;

#[test]
fn archetypes_are_found_by_name_hash() {
    let list = props::parse_ytyp(YTYP);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].0, 0x8A1E_B560);
    assert_eq!(list[1].0, rage_core::hash::joaat("prop_test_sign"));
    assert_eq!(
        props::stats(&list[0].1),
        vec![("size", "2.0 × 1.0 × 2.2".to_owned(), "m"), ("lod", "100".to_owned(), "m")]
    );
}

#[test]
fn props_come_from_the_prop_archives() {
    let base = "x64f.rpf/levels/gta5/props/roadside/v_signs.rpf/";
    assert_eq!(props::model_file(&format!("{base}prop_sign_01.ydr")), Some(("prop_sign_01".to_owned(), false)));
    assert_eq!(props::model_file(&format!("{base}prop_sign_01.yft")), Some(("prop_sign_01".to_owned(), true)));
    assert_eq!(props::model_file(&format!("{base}prop_sign_01_hi.ydr")), None);
    assert_eq!(props::model_file(&format!("{base}prop_sign_01_lod.ydr")), None);
    assert_eq!(props::model_file("x64e.rpf/levels/gta5/vehicles.rpf/adder.yft"), None);
    assert_eq!(props::class(&format!("{base}prop_sign_01.ydr")), "roadside");
    assert_eq!(props::class("x64c.rpf/levels/gta5/props/lev_des/v_set.rpf/a.ydr"), "lev des");
    let dlc = "update/x64/dlcpacks/mpheist4/dlc2.rpf/x64/levels/gta5/props/prop_h4.rpf/h4_prop.ydr";
    assert_eq!(props::class(dlc), "mpheist4");
    let patch = "update/x64/dlcpacks/patchday14ng/dlc.rpf/x64/levels/gta5/props/p.rpf/p.ydr";
    assert_eq!(props::class(patch), "patches");
    assert_eq!(props::set(dlc), "prop_h4");
}

#[test]
fn a_prop_brings_together_its_model_and_archetype() {
    let mut found = props::Found::default();
    found.archetypes.extend(props::parse_ytyp(YTYP).into_iter().map(|(h, f)| (h, ("x.ytyp".to_owned(), f))));
    let paths = vec!["x64f.rpf/levels/gta5/props/roadside/v_signs.rpf/prop_test_sign.ydr".to_owned()];
    let p = props::prop("prop_test_sign", &paths, false, &found);
    assert_eq!((p.class.as_str(), p.title.as_str(), p.info.as_str()), ("roadside", "v_signs", "drawable"));
    assert_eq!(p.meta_path, "x.ytyp");
    assert_eq!(p.ids.last().unwrap(), &("meta".to_owned(), "x.ytyp".to_owned()));
    let lone = props::prop("prop_lonely", &paths, true, &found);
    assert!(lone.meta_path.is_empty());
    assert_eq!(lone.ids.len(), 1);
}

#[test]
fn a_vehicle_becomes_an_asset_with_its_handling() {
    let v = found().vehicles().remove(0);
    let a = vehicles::asset(v.clone());
    assert_eq!(a.category, Category::Vehicles);
    assert_eq!((a.name.as_str(), a.info.as_str()), ("testcar", "car"));
    assert_eq!(a.extra, v.handling);
    assert_eq!(a.ids[0], ("handling".to_owned(), "TESTCAR".to_owned()));
    assert_eq!(a.hash(), rage_core::hash::joaat("testcar"));
}

#[test]
fn an_asset_named_by_its_hash_has_that_hash() {
    let hash = |name: &str| Asset { name: name.into(), ..Asset::default() }.hash();
    let joaat = rage_core::hash::joaat;
    assert_eq!(hash("hash_0E0E822D"), 0x0E0E_822D);
    assert_eq!(hash("hash_0e0e822d"), 0x0E0E_822D);
    assert_eq!(hash(&format!("hash_{:08X}", joaat("adder"))), hash("ADDER"));
    // Names that only look like it.
    assert_eq!(hash("hash_cafe"), joaat("hash_cafe"));
    assert_eq!(hash("hash_browns1"), joaat("hash_browns1"));
    assert_eq!(hash("hash_tray_01"), joaat("hash_tray_01"));
}

#[test]
fn a_name_that_is_a_64_bit_hash_says_so() {
    let long = |name: &str| Asset { name: name.into(), ..Asset::default() }.long_hash();
    assert_eq!(long("hash_0123456789ABCDEF"), Some(0x0123_4567_89AB_CDEF));
    assert_eq!(long("hash_0E0E822D"), None);
    assert_eq!(long("hash_0123456789abcdeZ"), None);
    assert_eq!(long("prop_am_volleyball_01a"), None);
}

#[test]
fn the_palette_colours_the_picture_by_its_alpha() {
    // Two palette columns: red for alpha below 128, blue above.
    let palette = [255, 0, 0, 255, 0, 0, 255, 255];
    let base = [255, 255, 255, 10, 128, 128, 128, 200];
    assert_eq!(super::tint::bake(&base, &palette, 2), vec![255, 0, 0, 255, 0, 0, 128, 255]);
}

#[test]
fn each_category_has_its_camera() {
    use super::thumbs::view;
    assert_eq!(view(Category::Vehicles).yaw, view(Category::Props).yaw);
    assert!(view(Category::Peds).yaw < 0.0);
    assert!(view(Category::Weapons).yaw > 1.5);
}

#[test]
fn peds_of_gta4_are_seen_from_the_front_whichever_way_they_are_built() {
    use super::thumbs::{view, view_of};
    use rage_formats::drawable::{Bone, Skeleton};
    let bone = |name: &str, parent: i16, y: f32| Bone {
        name: name.into(),
        parent,
        translation: [0.0, y, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
        ..Bone::default()
    };
    let facing = |y: f32| Skeleton { bones: vec![bone("Char_L_Foot", -1, 0.5), bone("Char_L_Toe0", 0, y)] };
    let front = view(Category::Peds).yaw;
    let yaw = |category, s: &Skeleton| view_of(category, Some(s)).yaw;
    assert_eq!(yaw(Category::Peds, &facing(-0.1)), front);
    assert!((yaw(Category::Peds, &facing(0.1)) - front - std::f32::consts::PI).abs() < 1e-6);
    assert_eq!(yaw(Category::Props, &facing(0.1)), view(Category::Props).yaw);
    assert_eq!(view_of(Category::Peds, None).yaw, front);
}

#[test]
fn a_prop_takes_the_dictionary_its_archetype_names() {
    // The yacht's light rigs are not named like their dictionary.
    let xml = r#"<CMapTypes><archetypes>
      <Item type="CBaseArchetypeDef"><name>hash_949F49C7</name><textureDictionary>apa_mp_apa_yacht_light</textureDictionary></Item>
      <Item type="CBaseArchetypeDef"><name>prop_other</name><textureDictionary /></Item>
    </archetypes></CMapTypes>"#;
    let wanted = rage_core::hash::joaat("apa_mp_apa_yacht_light");
    assert_eq!(props::texture_dictionary(xml, "APA_MP_APA_Y1_L1A"), Some(wanted));
    assert_eq!(props::texture_dictionary(xml, "prop_other"), None);
    assert_eq!(props::texture_dictionary(xml, "prop_missing"), None);
}

#[test]
fn every_game_has_a_key_of_its_own() {
    let keys: std::collections::HashSet<&str> = GAMES.into_iter().map(super::Game::key).collect();
    assert_eq!(keys.len(), GAMES.len());
    assert!(keys.iter().all(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())));
    assert_eq!(supported_games().len(), GAMES.len());
}

#[test]
fn a_folder_without_a_known_game_has_no_catalogue() {
    // A folder that does not exist holds no game.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-game");
    assert_eq!(game_of(&dir), None);
    assert!(!supports(&dir));
    assert!(catalogue(Category::Vehicles, &dir, None).is_empty());
}
