use rage_core::hash::joaat;
use rage_formats::drawable::Bone;

use super::*;

const XML: &str = r#"<R><L>
 <Item type="hash_454C2E3B"><Name value="gun" /><Elements><Item value="e_base" /></Elements><hash_20FA4150 value="asm" /></Item>
 <Item type="hash_454C2E3B"><Name value="old gun" /><Elements><Item value="e_base" /></Elements><hash_20FA4150 value="bare" /></Item>
 <Item type="hash_454C2E3B"><Name value="fist" /><Elements /><hash_20FA4150 value="0x00000000" /></Item>
 <Item type="hash_85492DC3"><Name value="e_base" /><hash_873EF899 value="base" /><hash_72F5E33E value="black" /></Item>
 <Item type="hash_85492DC3"><Name value="e_short" /><hash_873EF899 value="short" /></Item>
 <Item type="hash_85492DC3"><Name value="e_long" /><hash_873EF899 value="long" /><hash_72F5E33E value="steel" /></Item>
 <Item type="hash_85492DC3"><Name value="e_grip" /><hash_873EF899 value="grip" /></Item>
 <Item type="hash_85492DC3"><Name value="e_ammo" /><hash_873EF899 value="ammo" /></Item>
 <Item type="hash_5AD6772F"><Name value="asm" /><hash_D566F590>
  <Item><hash_4B621302 value="hash_5E1A828D" /><hash_C87176C1><Item><hash_CAC8083D value="e_base" /><hash_86C3D806 /></Item></hash_C87176C1></Item>
  <Item><hash_4B621302 value="" /><hash_C87176C1>
   <Item><hash_CAC8083D value="e_short" /><hash_86C3D806 type="hash_53EB52D6"><hash_86C3D806 type="hash_38D9AD3A"><hash_285CCECA value="i_long" /></hash_86C3D806></hash_86C3D806></Item>
   <Item><hash_CAC8083D value="e_long" /><hash_86C3D806 type="hash_FED5F24B"><hash_D566F590><Item type="hash_38D9AD3A"><hash_285CCECA value="x" /></Item>
    <Item type="hash_38D9AD3A"><hash_285CCECA value="i_long" /></Item></hash_D566F590></hash_86C3D806></Item></hash_C87176C1></Item>
  <Item><hash_4B621302 value="" /><hash_C87176C1>
   <Item><hash_CAC8083D value="e_short" /><hash_86C3D806 type="hash_E6B9CF20"><hash_D566F590><Item type="hash_38D9AD3A"><hash_285CCECA value="x" /></Item>
    <Item type="hash_38D9AD3A"><hash_285CCECA value="i_long" /></Item></hash_D566F590></hash_86C3D806></Item>
   <Item><hash_CAC8083D value="e_short" /><hash_86C3D806 type="hash_F91DF340" /></Item>
   <Item><hash_CAC8083D value="e_grip" /><hash_86C3D806 /></Item></hash_C87176C1></Item>
  <Item><hash_4B621302 value="hash_DE482D34" /><hash_C87176C1><Item><hash_CAC8083D value="e_ammo" /><hash_86C3D806 /></Item></hash_C87176C1></Item>
 </hash_D566F590></Item>
 <Item type="hash_5AD6772F"><Name value="bare" /><hash_D566F590 /></Item>
 <Item type="hash_BC92474A"><Name value="item" /><hash_A99C100B value="gun" /></Item>
 <Item type="hash_8D690CCF"><hash_BA466B50 value="item" /><hash_8BE4F909 /></Item>
 <Item type="hash_8D690CCF"><hash_BA466B50 value="item" /><hash_8BE4F909><Item value="i_long" /></hash_8BE4F909></Item>
</L></R>"#;

#[test]
fn a_gun_has_the_parts_of_its_first_build() {
    let mut found = Found::default();
    found.add(parse(XML));
    let parts = |found: &Found, i: usize| found.parts(&found.weapons[i]);
    let base = (joaat("base"), Some(joaat("black")));
    assert_eq!(parts(&found, 0), Some((base, vec![(joaat("long"), Some(joaat("steel"))), (joaat("grip"), None)])));
    assert_eq!(parts(&found, 1), Some((base, vec![])));
    assert_eq!(parts(&found, 2), None, "a fist has no assembly");

    let path = |name: &str| (joaat(name), format!("data.rpf/W_{name}.#dr"));
    let guns = Guns::of(&found, &Models(HashMap::from([path("base"), path("long")])));
    let long = ("data.rpf/W_long.#dr".to_owned(), Some(joaat("steel")));
    assert_eq!(guns.parts("data.rpf/w_base.#dr"), [long], "a part without a file is left out");
    assert_eq!(guns.materials("/games/vi/data.rpf/W_Base.#dr"), Some(joaat("black")));
    assert_eq!(guns.materials("data.rpf/w_long.#dr"), Some(joaat("steel")), "not a gun's base: its element's");
    assert_eq!(guns.parts("/games/vi/data.rpf/W_Base.#dr").len(), 1);
    assert!(guns.parts("data.rpf/w_long.#dr").is_empty());

    // Without a build nothing is fitted.
    found.builds.clear();
    assert_eq!(parts(&found, 0), Some((base, vec![(joaat("short"), None), (joaat("grip"), None)])));
}

#[test]
fn what_is_not_known_is_not_met() {
    let unknown = Condition::Not(Box::new(Condition::Unknown));
    assert!(!unknown.met(&HashSet::new()) && !Condition::Unknown.met(&HashSet::new()));
}

fn skeleton(bones: &[(&str, i16, [f32; 3])]) -> Skeleton {
    let bone = |&(name, parent, translation): &(&str, i16, [f32; 3])| Bone {
        name: name.to_owned(),
        parent,
        translation,
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
        ..Bone::default()
    };
    Skeleton { bones: bones.iter().map(bone).collect() }
}

#[test]
fn parts_sit_on_the_bones_named_like_theirs() {
    let base = skeleton(&[("root", -1, [0.0; 3]), ("WAP_Frame", 0, [1.0, 0.0, 0.0])]);
    let part =
        |name: &str, bones| (name.to_owned(), Drawable { skeleton: Some(skeleton(bones)), ..Drawable::default() });
    let parts = vec![
        // On the frame, which comes later; its own first bone is not at 0.
        part("barrel", &[("AAP_Barrel", -1, [0.0, 0.5, 0.0])]),
        part("frame", &[("AAP_Frame", -1, [0.0; 3]), ("WAP_barrel", 0, [0.0, 2.0, 0.0])]),
        part("lost", &[("AAP_Scope", -1, [0.0; 3])]),
        part("loose", &[("Barrel", -1, [0.0; 3])]),
        ("bare".to_owned(), Drawable::default()),
    ];
    let placed = place(&base, parts);
    let at: Vec<(&str, &[f32], usize)> =
        placed.iter().map(|p| (p.name.as_str(), &p.transform[12..15], p.bone)).collect();
    assert_eq!(at, [("frame", &[1.0, 0.0, 0.0][..], 1), ("barrel", &[1.0, 1.5, 0.0][..], 1)]);
}

/// Every part of every gun of the real game (`OPENRAGE_GAME_DIR`) is found
/// and has its place.
#[test]
#[ignore = "needs the game"]
fn gta6_game_gives_parts_with_a_place() {
    let game = std::path::PathBuf::from(std::env::var_os("OPENRAGE_GAME_DIR").expect("OPENRAGE_GAME_DIR"));
    crate::rpf9::register(Arc::new(|_| {}));
    let guns = guns(&game);
    let mut paths: Vec<_> = guns.by_base.iter().filter(|(_, parts)| !parts.is_empty()).collect();
    paths.sort();
    let (mut all, mut without) = (0, 0);
    for (path, parts) in &paths {
        let Ok((rage_rpf::vfs::Node::Rpf9File(rpf, i), _)) = rage_mods::resolve(&game, path, None) else {
            panic!("{path} is not there")
        };
        let base = crate::gta6_models::load(&rpf, i).unwrap();
        let gun = crate::gta6_models::gun_parts(&game, path, &base);
        let placed: HashSet<&str> = gun.parts.iter().map(|part| part.name.split('.').next().unwrap_or("")).collect();
        let name = |(part, _): &(String, Option<u32>)| {
            part.rsplit('/').next().unwrap_or(part).split('.').next().unwrap_or("").to_owned()
        };
        let lost: Vec<String> = parts.iter().map(name).filter(|part| !placed.contains(part.as_str())).collect();
        println!(
            "{path}: {} of {} parts, instead {}, lost {lost:?}, {} pictures of colours",
            placed.len(),
            parts.len(),
            gun.instead,
            gun.colours.len()
        );
        (all, without) = (all + parts.len(), without + lost.len());
    }
    println!("{} guns of {}, {without} of {all} parts without a place", paths.len(), guns.by_base.len());
    assert!(paths.len() > 30 && without * 20 < all);
}
