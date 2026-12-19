//! Weapons of GTA VI, from `weapon_metadata.rpf`. A weapon names its
//! elements, and an assembly with the parts that may go into each of its
//! slots; an element names its model. The model of a weapon is that of its
//! first element: of a gun, the piece the other parts are fixed to, which
//! the model loading does ([`crate::gta6::guns`]).

use std::collections::HashMap;
use std::path::Path;

use rayon::prelude::*;
use roxmltree::{Document, Node as Xml};

use super::super::vehicles::Fields;
use super::super::{Asset, Category, Stat};
use super::{File, Folder, Models, Names, child, child_hash, field, items_of, label, list, name_hash, value_hash};

pub(crate) const METADATA: &str = "packs.rpf/packs/base/data/weapons/weapon_metadata.rpf";
pub(crate) const MODELS: &str = "data.rpf/models/weapons.rpf";

/// The type of the index of those files; it has the weapons' names as text.
const INDEX: u32 = 0x3021_E8C0;
/// The types of a weapon, an element and an assembly.
pub(crate) const WEAPON: u32 = 0x454C_2E3B;
pub(crate) const ELEMENT: u32 = 0x8549_2DC3;
pub(crate) const ASSEMBLY: u32 = 0x5AD6_772F;
/// An element's model; a weapon's usual assembly; an assembly's slots, each
/// with its name and the elements that fit in.
pub(crate) const ELEMENT_MODEL: &str = "hash_873EF899";
pub(crate) const USUAL_ASSEMBLY: &str = "hash_20FA4150";
pub(crate) const SLOTS: &str = "hash_D566F590";
const SLOT_NAME: &str = "hash_5CCEFFC2";
pub(crate) const SLOT_OPTIONS: &str = "hash_C87176C1";
pub(crate) const OPTION_ELEMENT: &str = "hash_CAC8083D";
/// What a magazine holds, and how far the weapon reaches.
const CLIPS: &str = "hash_6D43951C";
const RANGES: &str = "hash_3EECC1F9";

/// A slot of an assembly: its name and the elements that fit in.
type Slot = (u32, Vec<u32>);

/// What the files define.
#[derive(Default)]
struct Found {
    weapons: Vec<Weapon>,
    /// The model of each element.
    elements: HashMap<u32, u32>,
    assemblies: HashMap<u32, Vec<Slot>>,
}

struct Weapon {
    meta_path: String,
    fields: Fields,
    elements: Vec<u32>,
    assembly: Option<u32>,
    stats: Vec<Stat>,
}

pub(super) fn catalogue(game_dir: &Path) -> Vec<Asset> {
    let Some(metadata) = Folder::open(game_dir, METADATA) else { return Vec::new() };
    let models = models(game_dir);
    let mut names = Names::new();
    models.stems().for_each(|s| names.add(s));
    let read = |file: &File| Some((file.path.clone(), metadata.xml(file)?));
    let files: Vec<(String, String)> = metadata.files().par_iter().filter_map(read).collect();
    files.iter().for_each(|(_, xml)| names.add_listed(xml, INDEX));
    let parts: Vec<Found> = files.par_iter().map(|(path, xml)| parse(xml, path, &names)).collect();
    let mut found = Found::default();
    for part in parts {
        found.weapons.extend(part.weapons);
        found.elements.extend(part.elements);
        found.assemblies.extend(part.assemblies);
    }
    found.weapons.iter().filter_map(|w| weapon(w, &found, &models, &names)).collect()
}

/// The models weapons may have.
pub(crate) fn models(game_dir: &Path) -> Models {
    let mut folders: Vec<Folder> = Folder::open(game_dir, MODELS).into_iter().collect();
    // Tools and balls are props.
    folders.extend(Folder::open(game_dir, super::props::PROPS).map(|f| f.archives(|_| true)).unwrap_or_default());
    Models::of(&folders)
}

fn parse(xml: &str, path: &str, names: &Names) -> Found {
    let mut found = Found::default();
    let Ok(doc) = Document::parse(xml) else { return found };
    found.weapons = items_of(&doc, WEAPON)
        .map(|item| Weapon {
            meta_path: path.to_owned(),
            fields: names.fields(item),
            elements: list(item, "Elements").into_iter().filter_map(item_hash).collect(),
            assembly: child_hash(item, USUAL_ASSEMBLY),
            stats: stats(item),
        })
        .collect();
    found.elements = items_of(&doc, ELEMENT)
        .filter_map(|item| Some((child_hash(item, "Name")?, child_hash(item, ELEMENT_MODEL)?)))
        .collect();
    found.assemblies = items_of(&doc, ASSEMBLY)
        .filter_map(|item| Some((child_hash(item, "Name")?, list(item, SLOTS).into_iter().map(slot).collect())))
        .collect();
    found
}

/// The hash in an item of a list of hashes.
pub(crate) fn item_hash(item: Xml) -> Option<u32> {
    super::super::vehicles::simple_value(item).map(|v| value_hash(&v)).filter(|h| *h != 0)
}

fn slot(item: Xml) -> Slot {
    let options = list(item, SLOT_OPTIONS).into_iter().filter_map(|o| child_hash(o, OPTION_ELEMENT)).collect();
    (child_hash(item, SLOT_NAME).unwrap_or_default(), options)
}

/// The first number above 0 in a field of this name below `node`.
fn number(node: Xml, name: &str) -> Option<f32> {
    let hash = name_hash(name);
    node.descendants()
        .filter(|n| n.is_element() && name_hash(n.tag_name().name()) == hash)
        .filter_map(|n| n.attribute("value")?.parse().ok())
        .find(|v: &f32| *v > 0.0)
}

fn stats(weapon: Xml) -> Vec<Stat> {
    let mut out = Vec::new();
    if let Some(clip) = child(weapon, CLIPS).and_then(|c| number(c, "Size")) {
        out.push(("clip", format!("{clip:.0}"), ""));
    }
    if let Some(range) = child(weapon, RANGES).and_then(|r| number(r, "WeaponRange")) {
        out.push(("range", format!("{range:.0}"), "m"));
    }
    out
}

/// A weapon, if a model is named for it and found (a fall or a bite is a
/// weapon to the game, too).
fn weapon(weapon: &Weapon, found: &Found, models: &Models, names: &Names) -> Option<Asset> {
    let name = field(&weapon.fields, "Name")?.to_owned();
    let slots = weapon.assembly.and_then(|a| found.assemblies.get(&a)).map(Vec::as_slice).unwrap_or_default();
    let first = slots.first().and_then(|(_, options)| options.first());
    let path = |element: &u32| models.0.get(found.elements.get(element)?);
    let model_path = weapon.elements.first().and_then(path).or_else(|| first.and_then(path))?.clone();
    let group = field(&weapon.fields, "Group").and_then(|g| label(g, "GROUP_"));
    let class = match group {
        _ if name.to_ascii_lowercase().starts_with("vehicle_") => super::super::weapons::VEHICLE.to_owned(),
        group => group.unwrap_or_else(|| "other".to_owned()),
    };
    Some(Asset {
        category: Category::Weapons,
        // The files link no text to it.
        title: String::new(),
        class,
        ids: super::super::file_rows(Some(&model_path), &weapon.meta_path),
        stats: weapon.stats.clone(),
        extra: slots.iter().map(|slot| slot_row(slot, found, names)).collect(),
        model_path: Some(model_path),
        meta_path: weapon.meta_path.clone(),
        fields: weapon.fields.clone(),
        name,
        ..Asset::default()
    })
}

/// A row of the parts table: the slot and the models that fit in.
fn slot_row((name, options): &Slot, found: &Found, names: &Names) -> (String, String) {
    let part = |element: &u32| names.of(*found.elements.get(element).unwrap_or(element));
    (names.of(*name), options.iter().map(part).collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rage_core::hash::joaat;

    const XML: &str = r#"<R><L>
        <Item type="hash_454C2E3B"><Name value="weapon_zz" /><Elements><Item value="el_core" /></Elements>
         <Group value="GROUP_PISTOL" /><hash_20FA4150 value="asm" />
         <hash_6D43951C><Item><Size value="12" /></Item></hash_6D43951C>
         <hash_3EECC1F9><WeaponRange value="250" /></hash_3EECC1F9></Item>
        <Item type="hash_454C2E3B"><Name value="weapon_bat" /><Elements /><hash_20FA4150 value="asm" /></Item>
        <Item type="hash_454C2E3B"><Name value="weapon_fall" /><Elements /><hash_20FA4150 value="0x00000000" /></Item>
        <Item type="hash_85492DC3"><Name value="el_core" /><hash_873EF899 value="w_core" /></Item>
        <Item type="hash_85492DC3"><Name value="el_barrel" /><hash_873EF899 value="0x00C0FFE1" /></Item>
        <Item type="hash_5AD6772F"><Name value="asm" /><hash_D566F590>
         <Item><hash_5CCEFFC2 value="root" /><hash_C87176C1><Item><hash_CAC8083D value="el_core" /></Item></hash_C87176C1></Item>
         <Item><hash_5CCEFFC2 value="barrel" /><hash_C87176C1><Item><hash_CAC8083D value="el_barrel" /></Item>
          <Item><hash_CAC8083D value="el_core" /></Item></hash_C87176C1></Item>
        </hash_D566F590></Item></L></R>"#;

    #[test]
    fn weapons_take_their_model_from_elements_or_assembly() {
        let mut names = Names::new();
        names.add("w_core");
        let found = parse(XML, "m.#mt", &names);
        let models = Models(HashMap::from([(joaat("w_core"), "w.rpf/w_core.#dr".to_owned())]));
        let assets: Vec<Asset> = found.weapons.iter().filter_map(|w| weapon(w, &found, &models, &names)).collect();
        // A fall has no model.
        assert_eq!(assets.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["weapon_zz", "weapon_bat"]);
        assert!(assets.iter().all(|a| a.model_path.as_deref() == Some("w.rpf/w_core.#dr")));
        assert_eq!(assets[0].class, "pistol");
        assert_eq!(assets[1].class, "other");
        assert_eq!(assets[0].stats, [("clip", "12".to_owned(), ""), ("range", "250".to_owned(), "m")]);
        let parts: Vec<(&str, &str)> = assets[0].extra.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(parts, [("root", "w_core"), ("barrel", "hash_00C0FFE1, w_core")]);
    }
}
