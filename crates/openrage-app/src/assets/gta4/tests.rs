use super::super::vehicles::value;
use super::data::{parse_combinations, parse_handling, parse_ped_parts};
use super::*;

#[test]
fn handling_rows_get_their_column_names_and_the_kinds_extra_ones() {
    let columns: Vec<String> = (1..=36).map(|n| format!("{n}.0")).collect();
    let text = format!(
        "; comment\nBIKER\t{}\r\n#OLD 1 2\n!\tBIKER\t0.15 2.0\n^ 0 std\n% \tboat 0.8\n$\tHELI 0.5\n",
        columns.join("  ")
    );
    let all = parse_handling(&text);
    let bike = &all["BIKER"];
    assert_eq!(bike.len(), 38);
    assert_eq!(value(bike, "fMass"), Some("1.0"));
    assert_eq!(value(bike, "fV"), Some("11.0"));
    assert_eq!(value(bike, "nAnimGroup"), Some("36.0"));
    assert_eq!(value(bike, "LeanFwdCOM"), Some("0.15"));
    assert_eq!(value(&all["BOAT"], "BBoxFwd"), Some("0.8"));
    assert_eq!(value(&all["HELI"], "Thrust"), Some("0.5"));
    assert_eq!(all.len(), 3);
    let stats = vehicles::stats(bike);
    assert_eq!(stats[0], ("speed", "11".to_owned(), "km/h"));
    assert_eq!(stats[1], ("mass", "1".to_owned(), "kg"));
    assert_eq!(stats[2], ("gears", "8".to_owned(), ""));
}

#[test]
fn colour_combinations_have_three_or_four_numbers() {
    let text = "col\n1,2,3,-,red # 0\nend\ncar3\nVan 1,2,3 4,5,6, # two\nend\ncar4\nboat,\t1,2,3,4, 89.113,5,6,\nend\nlost, 1,2,3\n";
    let all = parse_combinations(text);
    assert_eq!(all["van"], [vec![1, 2, 3], vec![4, 5, 6]]);
    assert_eq!(all["boat"], [vec![1, 2, 3, 4], vec![89, 113, 5, 6]]);
    assert_eq!(all.len(), 2);
}

#[test]
fn a_peds_parts_are_counted() {
    let text =
        "M_Y_Test,\t3\n#slot geometry\nfeet,\t0, 0\nuppr,\t0, 0\nuppr,\t1, 0\nend\nF_Y_Test, 1\nhead, 0, 0\nend\n";
    let all = parse_ped_parts(text);
    assert_eq!(all["m_y_test"], [("feet".to_owned(), 1), ("uppr".to_owned(), 2)]);
    assert_eq!(all["f_y_test"], [("head".to_owned(), 1)]);
}

#[test]
fn vehicles_are_sorted_by_type_and_cars_by_their_flags() {
    let of = |kind: &str, anims: &str, flags: &str| {
        let row = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        vehicles::class(&vec![row("Type", kind), row("Anims", anims), row("Flags", flags)]).to_owned()
    };
    assert_eq!(of("bike", "", "noboot"), "bike");
    assert_eq!(of("car", "VEH@STD", "-"), "car");
    assert_eq!(of("car", "VEH@LOW", "noboot+sports"), "sports");
    assert_eq!(of("car", "VEH@VAN", "isvan+big"), "van");
    assert_eq!(of("car", "VEH@TRUCK", "big+avoidturns"), "truck");
    assert_eq!(of("car", "VEH@BUS", "noboot+big"), "bus");
}

#[test]
fn weapons_need_a_model_and_flatten_their_fields() {
    let xml = r#"<weaponinfo><weapon type="UNARMED"><data slot="UNARMED"/></weapon><weapon type="CAMERA"/>
        <weapon type="PISTOL"><data slot="HANDGUN" clipsize="17" weaponrange="50.0"><damage base="25"/>
        <aiming accuracy="0.5"><offset x="0.1"/></aiming><flags><flag>CAN_AIM</flag><flag>GUN</flag></flags></data>
        <assets model="w_glock"/></weapon></weaponinfo>"#;
    let all = weapons::parse(xml);
    assert_eq!(all.len(), 1);
    let w = &all[0];
    assert_eq!((w.name.as_str(), w.model.as_str()), ("PISTOL", "w_glock"));
    assert_eq!(value(&w.fields, "damage.base"), Some("25"));
    assert_eq!(value(&w.fields, "aiming.offset.x"), Some("0.1"));
    assert_eq!(value(&w.fields, "flags"), Some("CAN_AIM GUN"));
    let stats = weapons::stats(&w.fields);
    assert_eq!(
        stats.iter().map(|s| (s.0, s.1.as_str())).collect::<Vec<_>>(),
        [("damage", "25"), ("clip", "17"), ("range", "50")]
    );
    assert!(weapons::parse("<no xml").is_empty());
}

#[test]
fn episode_weapons_are_named_per_episode() {
    assert_eq!(weapons::title("", "PISTOL"), "Pistol");
    assert_eq!(weapons::title("TLAD/", "EPISODIC_2"), "Street Sweeper");
    assert_eq!(weapons::title("TBoGT/", "EPISODIC_9"), "Pistol .44");
    assert_eq!(weapons::title("TBoGT/", "DEAGLE"), "Combat Pistol", "like the base game's");
    assert_eq!(weapons::title("TLAD/", "EPISODIC_99"), "EPISODIC_99");
}

#[test]
fn peds_are_sorted_by_name_and_type() {
    let cases = [
        ("player", "PLAYER1", "player"),
        ("M_Y_Multiplayer", "CIVMALE", "player"),
        ("ig_Anna", "CIVFEMALE", "story"),
        ("CS_Baz", "CIVMALE", "cutscene"),
        ("LostBuddy_01", "GANG_BIKER_2", "gang"),
        ("M_Y_Cop", "COP", "service"),
        ("F_M_Business_01", "CIVFEMALE", "ambient"),
        ("superlod", "CIVMALE", "other"),
    ];
    for (name, kind, class) in cases {
        assert_eq!(peds::class(name, kind), class, "{name}");
    }
}

#[test]
fn only_the_prop_folders_hold_props() {
    let class = |p: &str| props::class(p);
    assert_eq!(class("pc/data/maps/props/roadside/bins.ide").as_deref(), Some("roadside"));
    assert_eq!(class("pc/data/maps/props/lev_des/icons.ide").as_deref(), Some("lev des"));
    assert_eq!(class("TLAD/pc/data/maps/props/e1_xref.ide").as_deref(), Some("e1 xref"));
    assert_eq!(class("pc/data/maps/interiors/int_props/props_ab.ide").as_deref(), Some("interior"));
    assert_eq!(class("pc/data/maps/generic/procobj.ide").as_deref(), Some("generated"));
    assert_eq!(class("pc/data/maps/manhat/manhat01.ide"), None);
    assert_eq!(class("pc/data/maps/interiors/generic/bars_1.ide"), None);
}

#[test]
fn the_episode_is_the_first_folder() {
    assert_eq!(Gta4.dlc("TLAD/common/data/peds.ide"), Some("TLAD"));
    assert_eq!(Gta4.dlc("tbogt/common/data/peds.ide"), Some("tbogt"));
    assert_eq!(Gta4.dlc("common/data/peds.ide"), None);
    assert_eq!(episode_of("tbogt/pc/x.img"), "TBoGT/");
    assert_eq!(episode_of("pc/TLAD/x.img"), "");
}
