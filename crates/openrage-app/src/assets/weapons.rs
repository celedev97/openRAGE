//! Weapons of GTA V: the `CWeaponInfo` entries of the `weapons*.meta` files
//! (base game and every DLC pack), their display names from the game's text
//! and their models (`.ydr` in `weapons.rpf`). Weapons without a model
//! (fists, vehicle guns, gadgets) are left out.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rage_crypto::GtaVKeys;
use rage_rpf::{EntryId, Rpf7};

use super::vehicles::{Fields, item_fields, label_text, value};
use super::{Asset, Category, Stat, enum_label, scan};

/// One weapon definition: its fields and the components per attach bone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponInfo {
    pub fields: Fields,
    /// Component name → the bone it is attached to.
    pub components: Fields,
}

/// The weapon definitions (`CWeaponInfo`) of a `weapons*.meta`.
pub fn parse_weapons_meta(xml: &str) -> Vec<WeaponInfo> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    doc.descendants()
        .filter(|n| n.has_tag_name("Item") && n.attribute("type") == Some("CWeaponInfo"))
        .map(|item| WeaponInfo { fields: item_fields(item), components: components(item) })
        .filter(|w| value(&w.fields, "Name").is_some())
        .collect()
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn components(item: roxmltree::Node) -> Fields {
    let mut out = Fields::new();
    let points = child(item, "AttachPoints").into_iter().flat_map(|p| p.children().filter(|c| c.has_tag_name("Item")));
    for point in points {
        let bone = child(point, "AttachBone").and_then(|b| b.text()).unwrap_or_default().trim().to_owned();
        let names =
            child(point, "Components").into_iter().flat_map(|c| c.children().filter(|c| c.has_tag_name("Item")));
        for name in names.filter_map(|c| child(c, "Name")?.text()) {
            out.push((name.trim().to_owned(), bone.clone()));
        }
    }
    out
}

/// Whether a metadata file may hold weapon definitions (`weapons.meta`,
/// `weaponheavypistol.meta`, `weapons_pistol_mk2.meta`, `vehicleweapons.meta`).
pub fn is_weapons_meta(name: &str) -> bool {
    const OTHER: [&str; 5] = ["animations", "components", "targetsequence", "archetypes", "shop_"];
    name.ends_with(".meta") && name.contains("weapon") && !OTHER.iter().any(|o| name.contains(o))
}

/// What the archives hold for the weapon list.
#[derive(Default)]
pub struct Found {
    /// `weapons*.meta` files: virtual path and definitions, in reading order.
    pub metas: Vec<(String, Vec<WeaponInfo>)>,
    /// Model name (lower case) → virtual paths of its `.ydr`, in reading order.
    pub models: HashMap<String, Vec<String>>,
    /// Text label hash → text.
    pub texts: HashMap<u32, String>,
}

impl Found {
    fn merge(&mut self, other: Found) {
        self.metas.extend(other.metas);
        scan::merge_models(&mut self.models, other.models);
        self.texts.extend(other.texts);
    }

    /// The weapons with a model, later definitions replacing earlier ones, sorted by name.
    pub fn weapons(&self) -> Vec<Asset> {
        let mut by_name: HashMap<String, Asset> = HashMap::new();
        for (path, infos) in &self.metas {
            for info in infos {
                if let Some(w) = weapon(info, path, self) {
                    by_name.insert(w.name.to_ascii_lowercase(), w);
                }
            }
        }
        let mut out: Vec<Asset> = by_name.into_values().collect();
        // Hand weapons first, the guns and bombs of vehicles after them.
        out.sort_by_key(|w| (w.class == VEHICLE, w.name.to_ascii_lowercase()));
        out
    }
}

/// A weapon from its definition and what else was found; `None` without a model.
pub fn weapon(info: &WeaponInfo, meta_path: &str, found: &Found) -> Option<Asset> {
    let f = &info.fields;
    let model = value(f, "Model")?.to_ascii_lowercase();
    let name = value(f, "Name")?.to_owned();
    let (model_path, older_models) = scan::newest(found.models.get(&model).map(Vec::as_slice));
    let group = match value(f, "Group") {
        _ if is_vehicle_weapon(&name) => VEHICLE.to_owned(),
        Some(g) => enum_label(g, "GROUP_"),
        None => "other".to_owned(),
    };
    Some(Asset {
        game: super::GTA5,
        category: Category::Weapons,
        title: label_text(&found.texts, value(f, "HumanNameHash").filter(|l| !l.eq_ignore_ascii_case("WT_INVALID")))
            .unwrap_or_else(|| name.clone()),
        class: group,
        info: value(f, "DamageType").map(|d| enum_label(d, "")).filter(|d| d != "none").unwrap_or_default(),
        ids: super::file_rows(model_path.as_ref(), meta_path),
        stats: stats(f),
        model_path,
        older_models,
        meta_path: meta_path.to_owned(),
        fields: f.clone(),
        extra: info.components.clone(),
        paint: None,
        name,
    })
}

/// The class of the weapons of vehicles (`VEHICLE_WEAPON_BOMB`, `WEAPON_VEHICLE_ROCKET`).
pub const VEHICLE: &str = "vehicle";

fn is_vehicle_weapon(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("VEHICLE_WEAPON_") || upper.starts_with("WEAPON_VEHICLE_")
}

/// Damage per shot, rounds per clip and range.
pub fn stats(f: &Fields) -> Vec<Stat> {
    let number = |name: &str| value(f, name).and_then(|s| s.parse::<f32>().ok());
    let mut out = Vec::new();
    if let Some(damage) = number("Damage").filter(|d| *d > 0.0) {
        out.push(("damage", format!("{damage:.0}"), ""));
    }
    if let Some(clip) = number("ClipSize").filter(|c| *c > 0.0) {
        out.push(("clip", format!("{clip:.0}"), ""));
    }
    if let Some(range) = number("WeaponRange").filter(|r| *r > 0.0) {
        out.push(("range", format!("{range:.0}"), "m"));
    }
    out
}

/// Weapon models: `.ydr` files in a `weapons.rpf` (not the high-detail ones).
pub fn model_name(path: &str) -> Option<String> {
    let (file, parent) = scan::file_and_parent(path);
    let stem = file.strip_suffix(".ydr")?;
    (parent == "weapons.rpf" && !stem.ends_with("_hi")).then(|| stem.to_owned())
}

fn visit(a: &Rpf7, id: EntryId, path: &str, found: &mut Found) {
    if let Some(model) = model_name(path) {
        found.models.entry(model).or_default().push(path.to_owned());
        return;
    }
    let (file, _) = scan::file_and_parent(path);
    if is_weapons_meta(&file) {
        if let Some(xml) = scan::xml(a, id) {
            let infos = parse_weapons_meta(&xml);
            if !infos.is_empty() {
                found.metas.push((path.to_owned(), infos));
            }
        }
    } else {
        scan::add_texts(a, id, path, &mut found.texts);
    }
}

/// The weapons of the GTA V game in `game_dir`, sorted by name.
pub fn catalogue(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Vec<Asset> {
    crate::progress::set("Reading the weapons", 0, 0);
    let mut found = Found::default();
    for part in scan::archives(game_dir, keys, &visit) {
        found.merge(part);
    }
    crate::progress::clear();
    found.weapons()
}
