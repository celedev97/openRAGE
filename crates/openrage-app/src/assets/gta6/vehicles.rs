//! Vehicles of GTA VI. `vehicle_metadata.rpf` has one file per vehicle with
//! its model, make, class and more; `vehiclehandling.#mt` the handling. The
//! models are the `.#ft` files of the vehicle archives, the names the
//! game's interface texts.

use std::collections::HashMap;
use std::path::Path;

use rayon::prelude::*;
use roxmltree::Document;

use super::super::vehicles::Fields;
use super::super::{Asset, Category, Stat};
use super::{Folder, Models, Names, Texts, child, child_hash, field, items_of, label, list, value_hash};

const METADATA: &str = "packs.rpf/packs/base/data/vehicles/vehicle_metadata.rpf";
const HANDLING: &str = "data.rpf/data/vehiclehandling.#mt";
const MODELS: &str = "levels.rpf/levels/americas/vehicles";
/// An archive there with thousands of parts and no vehicle: slow to open.
const PARTS: &str = "vehicle_propsets.rpf";
/// Larger files repeat what the vehicles' own files define (those take at
/// most 2 MiB, the others 16 and more).
const LARGEST: u64 = 8 << 20;

/// The type of a vehicle's definition.
const VEHICLE: u32 = 0xE59A_A857;
/// The type of a vehicle's handling, the fields with its name and with the
/// one it builds on, and its parts.
const HANDLING_ITEM: u32 = 0x9077_9A14;
const HANDLING_NAME: &str = "hash_93DB5464";
const HANDLING_PARENT: &str = "hash_49A01A86";
const HANDLING_PARTS: &str = "hash_41C8DEC7";

pub(super) fn catalogue(game_dir: &Path) -> Vec<Asset> {
    let Some(metadata) = Folder::open(game_dir, METADATA) else { return Vec::new() };
    let archives = Folder::open(game_dir, MODELS).map(|f| f.archives(|name| name != PARTS)).unwrap_or_default();
    let models = Models::of(&archives);
    let mut names = Names::new();
    models.stems().for_each(|s| names.add(s));
    let (texts, handling) = rayon::join(
        || Texts::read(game_dir),
        || crate::metadata::load(game_dir, None, HANDLING).map(|x| parse_handling(&x.text, &names)).unwrap_or_default(),
    );
    let files = metadata.files();
    let wanted = files.par_iter().filter(|f| f.size <= LARGEST && metadata.mentions(f, VEHICLE));
    let found: Vec<Asset> = wanted
        .flat_map_iter(|file| {
            let defined = metadata.xml(file).map(|xml| parse_vehicles(&xml, &names)).unwrap_or_default();
            defined.into_iter().filter_map(|f| vehicle(f, &file.path, &models, &texts, &handling))
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|a| seen.insert(a.name.to_ascii_lowercase())).collect()
}

/// The vehicles a file defines: their simple fields.
fn parse_vehicles(xml: &str, names: &Names) -> Vec<Fields> {
    let Ok(doc) = Document::parse(xml) else { return Vec::new() };
    items_of(&doc, VEHICLE).map(|item| names.fields(item)).collect()
}

/// The handling by the hash of its name: the simple fields the file gives it
/// itself. What it takes over from its parent is not worked out, so the
/// parent is named instead.
fn parse_handling(xml: &str, names: &Names) -> HashMap<u32, Fields> {
    let Ok(doc) = Document::parse(xml) else { return HashMap::new() };
    let entries = items_of(&doc, HANDLING_ITEM).filter_map(|item| {
        let mut fields: Fields = list(item, HANDLING_PARTS).into_iter().flat_map(|part| names.fields(part)).collect();
        if let Some(parent) = child_hash(item, HANDLING_PARENT) {
            fields.insert(0, ("parent".to_owned(), names.of(parent)));
        }
        child(item, HANDLING_NAME)?;
        Some((child_hash(item, HANDLING_NAME)?, fields))
    });
    entries.collect()
}

/// A vehicle from its definition.
fn vehicle(
    fields: Fields,
    meta_path: &str,
    models: &Models,
    texts: &Texts,
    handling: &HashMap<u32, Fields>,
) -> Option<Asset> {
    let name = field(&fields, "modelName")?.to_owned();
    let model_path = models.0.get(&value_hash(&name)).cloned();
    let make = texts.of(field(&fields, "vehicleMakeName"));
    let title = match (make, texts.of(field(&fields, "gameName"))) {
        (Some(make), Some(text)) => format!("{make} {text}"),
        (None, Some(text)) => text.to_owned(),
        (_, None) => String::new(),
    };
    let handling_id = field(&fields, "handlingId").unwrap_or_default().to_owned();
    let extra = handling.get(&value_hash(&handling_id)).cloned().unwrap_or_default();
    let mut ids = vec![("handling".to_owned(), handling_id)];
    ids.extend(super::super::file_rows(model_path.as_ref(), meta_path));
    Some(Asset {
        category: Category::Vehicles,
        title,
        class: field(&fields, "vehicleClass").and_then(|c| label(c, "VC_")).unwrap_or_else(|| "other".to_owned()),
        info: field(&fields, "type").and_then(|t| label(t, "VEHICLE_TYPE_")).unwrap_or_default(),
        stats: stats(&fields, &extra),
        ids,
        model_path,
        meta_path: meta_path.to_owned(),
        fields,
        extra,
        name,
        ..Asset::default()
    })
}

fn stats(fields: &Fields, handling: &Fields) -> Vec<Stat> {
    let number = |fields, name| field(fields, name).and_then(|v| v.parse::<f32>().ok()).filter(|n| *n > 0.0);
    let mut out = Vec::new();
    if let Some(mass) = number(handling, "fMass") {
        out.push(("mass", format!("{mass:.0}"), "kg"));
    }
    if let Some(year) = number(fields, "year") {
        out.push(("year", format!("{year:.0}"), ""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rage_core::hash::joaat;

    #[test]
    fn a_vehicle_takes_its_names_model_and_own_handling() {
        let names = Names::new();
        let xml = r#"<R><Data>
            <Item type="hash_00000001"><modelName>other</modelName></Item>
            <Item type="hash_E59AA857">
             <modelName>Sled</modelName><year value="1999" /><gameName>sled</gameName>
             <vehicleMakeName>acme</vehicleMakeName><handlingId>SLED</handlingId>
             <vehicleClass>VC_OFF_ROAD</vehicleClass><type>VEHICLE_TYPE_CAR</type>
            </Item></Data></R>"#;
        let vehicles = parse_vehicles(xml, &names);
        assert_eq!(vehicles.len(), 1);
        let handling = parse_handling(
            &format!(
                r#"<R><L><Item type="hash_90779A14"><hash_93DB5464 value="0x{:08X}" /><hash_49A01A86 value="0x00C0FFE1" />
                 <hash_41C8DEC7><Item type="a"><hash_{:08X} value="850" /><hash_00000005 value="" /></Item></hash_41C8DEC7>
                </Item></L></R>"#,
                joaat("sled"),
                super::super::name_hash("fMass"),
            ),
            &names,
        );
        let models = Models(HashMap::from([(joaat("sled"), "v.rpf/sled.#ft".to_owned())]));
        let texts = Texts(HashMap::from([(joaat("sled"), "Sled".to_owned()), (joaat("acme"), "Acme".to_owned())]));
        let asset = vehicle(vehicles[0].clone(), "m.#mt", &models, &texts, &handling).unwrap();
        assert_eq!((asset.name.as_str(), asset.title.as_str()), ("Sled", "Acme Sled"));
        assert_eq!((asset.class.as_str(), asset.info.as_str()), ("off road", "car"));
        assert_eq!(asset.model_path.as_deref(), Some("v.rpf/sled.#ft"));
        assert_eq!(asset.stats, [("mass", "850".to_owned(), "kg"), ("year", "1999".to_owned(), "")]);
        assert_eq!(
            asset.extra,
            [("parent".to_owned(), "hash_00C0FFE1".to_owned()), ("fMass".to_owned(), "850".to_owned())]
        );
    }

    #[test]
    fn a_vehicle_without_texts_keeps_its_model_name() {
        let fields = vec![
            ("modelName".to_owned(), "sled".to_owned()),
            ("year".to_owned(), "-1".to_owned()),
            ("vehicleClass".to_owned(), "hash_C3E4F1AC".to_owned()),
        ];
        let asset = vehicle(fields, "m", &Models::default(), &Texts::default(), &HashMap::new()).unwrap();
        assert_eq!((asset.title.as_str(), asset.class.as_str()), ("", "other"));
        assert_eq!(asset.model_path, None);
        assert!(asset.stats.is_empty());
    }
}
