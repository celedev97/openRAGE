//! Weapons of GTA IV: `WeaponInfo.xml` and the drawables in `weapons*.img`.
//! Those without a model (fists, vehicle guns) are left out.

use super::super::vehicles::{Fields, value};
use super::super::{Asset, Category, Stat, enum_label};
use super::{Files, data, last_of_each_name, split_models};

/// The columns of the `weap` section of `default.ide`.
pub const MODEL_COLUMNS: [&str; 6] = ["ModelName", "TxdName", "AnimGroup", "ObjectCount", "DrawDistance", "Flags"];

/// A weapon of `WeaponInfo.xml`: its type, model and fields.
#[derive(Debug, PartialEq)]
pub struct Info {
    pub name: String,
    pub model: String,
    pub fields: Fields,
}

/// The weapons with a model of a `WeaponInfo.xml`. The fields are the
/// attributes of `data` and, with their element in front, of what it holds
/// (`damage.base`); the flags are one field.
pub fn parse(xml: &str) -> Vec<Info> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    doc.root_element()
        .children()
        .filter(|n| n.has_tag_name("weapon"))
        .filter_map(|w| {
            let child = |tag: &str| w.children().find(|c| c.has_tag_name(tag));
            let model = child("assets")?.attribute("model").filter(|m| !m.is_empty())?.to_owned();
            let mut fields = Fields::new();
            if let Some(data) = child("data") {
                add_fields(data, "", &mut fields);
            }
            Some(Info { name: w.attribute("type")?.to_owned(), model, fields })
        })
        .collect()
}

fn add_fields(node: roxmltree::Node, prefix: &str, out: &mut Fields) {
    out.extend(node.attributes().map(|a| (format!("{prefix}{}", a.name()), a.value().to_owned())));
    for child in node.children().filter(roxmltree::Node::is_element) {
        let tag = child.tag_name().name();
        if tag == "flags" {
            let flags: Vec<&str> = child.children().filter_map(|f| f.text()).map(str::trim).collect();
            let flags: Vec<&str> = flags.into_iter().filter(|f| !f.is_empty()).collect();
            out.push(("flags".to_owned(), flags.join(" ")));
        } else {
            add_fields(child, &format!("{prefix}{tag}."), out);
        }
    }
}

/// Readable names by episode and type. The game's texts name weapons only
/// under hashes whose keys are not known, and the types of the episodes are
/// mere numbers.
const NAMES: [(&str, &str, &str); 35] = [
    ("", "BASEBALLBAT", "Baseball Bat"),
    ("", "POOLCUE", "Pool Cue"),
    ("", "KNIFE", "Knife"),
    ("", "PISTOL", "Pistol"),
    ("", "DEAGLE", "Combat Pistol"),
    ("", "SHOTGUN", "Pump Shotgun"),
    ("", "BARETTA", "Combat Shotgun"),
    ("", "MICRO_UZI", "Micro-SMG"),
    ("", "MP5", "SMG"),
    ("", "AK47", "Assault Rifle"),
    ("", "M4", "Carbine Rifle"),
    ("", "SNIPERRIFLE", "Combat Sniper"),
    ("", "M40a1", "Sniper Rifle"),
    ("", "RLAUNCHER", "RPG"),
    ("", "GRENADE", "Grenade"),
    ("", "MOLOTOV", "Molotov"),
    ("", "ROCKET", "Rocket"),
    ("TLAD/", "EPISODIC_4", "Pool Cue"),
    ("TLAD/", "EPISODIC_1", "Grenade Launcher"),
    ("TLAD/", "EPISODIC_2", "Street Sweeper"),
    ("TLAD/", "EPISODIC_6", "Sawn-Off Shotgun"),
    ("TLAD/", "EPISODIC_7", "Automatic 9mm"),
    ("TLAD/", "EPISODIC_5", "Launcher Grenade"),
    ("TLAD/", "EPISODIC_8", "Pipe Bomb"),
    ("TBoGT/", "EPISODIC_1", "Grenade Launcher"),
    ("TBoGT/", "EPISODIC_5", "Launcher Grenade"),
    ("TBoGT/", "EPISODIC_9", "Pistol .44"),
    ("TBoGT/", "EPISODIC_10", "Explosive Shotgun"),
    ("TBoGT/", "EPISODIC_11", "Automatic Shotgun"),
    ("TBoGT/", "EPISODIC_12", "Assault SMG"),
    ("TBoGT/", "EPISODIC_13", "Gold SMG"),
    ("TBoGT/", "EPISODIC_14", "Advanced MG"),
    ("TBoGT/", "EPISODIC_15", "Advanced Sniper"),
    ("TBoGT/", "EPISODIC_16", "Sticky Bomb"),
    ("TBoGT/", "EPISODIC_18", "Rocket"),
];

/// The readable name of a weapon type, else the type itself.
pub fn title(episode: &str, name: &str) -> String {
    let of = |e: &str| NAMES.iter().find(|(from, n, _)| *from == e && n.eq_ignore_ascii_case(name));
    of(episode).or_else(|| of("")).map_or_else(|| name.to_owned(), |(.., title)| (*title).to_owned())
}

/// The weapons with a model `episode` defines.
pub fn of_episode(files: &Files, episode: &str) -> Vec<Asset> {
    let Some((path, text)) = files.text(&format!("{episode}common/data/WeaponInfo.xml")) else { return Vec::new() };
    let ide = ["", episode].map(|e| files.text_or_empty(&format!("{e}common/data/default.ide")));
    let rows: Vec<Vec<&str>> =
        ide.iter().flat_map(|t| crate::gta4::ide_records(t, &["weap"])).map(|(_, row)| row).collect();
    let list = parse(&text)
        .into_iter()
        .map(|w| {
            let (model_path, older_models) = split_models(files.models(episode, &w.model, &["wdr", "wft"], "weapons"));
            let row = rows.iter().rev().find(|r| r[0].eq_ignore_ascii_case(&w.model));
            let label = |field: &str| value(&w.fields, field).map(|v| enum_label(v, "")).unwrap_or_default();
            Asset {
                category: Category::Weapons,
                title: title(episode, &w.name),
                class: label("group"),
                info: label("damagetype"),
                ids: super::super::file_rows(model_path.as_ref(), &path),
                stats: stats(&w.fields),
                model_path,
                older_models,
                meta_path: path.clone(),
                extra: row.map(|r| data::named(&MODEL_COLUMNS, r)).unwrap_or_default(),
                fields: w.fields,
                name: w.name,
                ..Asset::default()
            }
        })
        .collect();
    last_of_each_name(list)
}

/// Damage per shot, rounds per clip and range.
pub fn stats(fields: &Fields) -> Vec<Stat> {
    let number = |name: &str| value(fields, name).and_then(|s| s.parse::<f32>().ok()).filter(|n| *n > 0.0);
    let rows = [("damage", "damage.base", ""), ("clip", "clipsize", ""), ("range", "weaponrange", "m")];
    rows.into_iter().filter_map(|(key, field, unit)| Some((key, format!("{:.0}", number(field)?), unit))).collect()
}
