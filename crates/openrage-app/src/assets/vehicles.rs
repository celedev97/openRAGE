//! Vehicles of GTA V: `vehicles.meta` (model, names, class), `handling.meta`
//! (mass, engine, brakes …), display names from the game's `.gxt2` text
//! tables and the `.yft` model of each, collected from every archive.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rage_crypto::GtaVKeys;
use rage_rpf::{EntryId, Rpf7, vfs};
use rayon::prelude::*;

use super::enum_label;
use super::paint::{self, Paint};

/// One vehicle as the game defines it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vehicle {
    /// Model name (`baller2`).
    pub name: String,
    /// Display name with make (`Gallivanter Baller`), or the name.
    pub title: String,
    /// Class (`suv`, `off road`).
    pub class: String,
    /// Type (`car`, `heli`).
    pub kind: String,
    /// Its `handlingId`.
    pub handling_id: String,
    /// Virtual path of its model (`.yft`), if found: the last one read.
    pub model_path: Option<String>,
    /// Models of the same name read before it, the latest first (a patch
    /// may put an empty placeholder over the real model).
    pub older_models: Vec<String>,
    /// Virtual path of the `vehicles.meta` that defines it.
    pub meta_path: String,
    /// The simple fields of its `vehicles.meta` entry, in file order.
    pub fields: Vec<(String, String)>,
    /// The simple fields of its `handling.meta` entry, in file order.
    pub handling: Vec<(String, String)>,
    /// The paint of its preview picture, from its colour combinations.
    pub paint: Option<Paint>,
}

impl Vehicle {
    /// The value of the `vehicles.meta` field `name`.
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The value of the `handling.meta` field `name`.
    pub fn handling_value(&self, name: &str) -> Option<&str> {
        self.handling.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// Fields of one entry: name and value.
pub type Fields = Vec<(String, String)>;

/// The value of a simple element: its `value` (or `ref`) attribute, `x, y, z`
/// of a vector, or its text. `None` for elements with children.
pub(crate) fn simple_value(node: roxmltree::Node) -> Option<String> {
    if let Some(v) = node.attribute("value").or_else(|| node.attribute("ref")) {
        return Some(v.to_owned());
    }
    if let (Some(x), Some(y)) = (node.attribute("x"), node.attribute("y")) {
        let z = node.attribute("z").map(|z| format!(", {z}")).unwrap_or_default();
        return Some(format!("{x}, {y}{z}"));
    }
    if node.children().any(|c| c.is_element()) {
        return None;
    }
    Some(node.text().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The simple fields of an `<Item>`, in order.
pub(super) fn item_fields(item: roxmltree::Node) -> Fields {
    item.children()
        .filter(|c| c.is_element())
        .filter_map(|c| Some((c.tag_name().name().to_owned(), simple_value(c)?)))
        .collect()
}

/// The `<Item>`s under the child `list` of the document's root.
fn items<'a>(doc: &'a roxmltree::Document, list: &str) -> Vec<roxmltree::Node<'a, 'a>> {
    doc.root_element()
        .children()
        .filter(|c| c.has_tag_name(list))
        .flat_map(|l| l.children().filter(|c| c.has_tag_name("Item")))
        .collect()
}

/// The vehicles a `vehicles.meta` (as XML) defines, with their fields.
pub fn parse_vehicles_meta(xml: &str) -> Vec<Fields> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    items(&doc, "InitDatas").into_iter().map(item_fields).filter(|f| has(f, "modelName")).collect()
}

/// The handling entries of a `handling.meta`, by `handlingName` (upper case).
pub fn parse_handling_meta(xml: &str) -> HashMap<String, Fields> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return HashMap::new() };
    items(&doc, "HandlingData")
        .into_iter()
        .map(item_fields)
        .filter_map(|f| Some((value(&f, "handlingName")?.to_ascii_uppercase(), f)))
        .collect()
}

pub(super) fn value<'a>(fields: &'a Fields, name: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

fn has(fields: &Fields, name: &str) -> bool {
    value(fields, name).is_some()
}

/// Display text for a text label, `None` for empty and `NULL` labels.
pub(super) fn label_text(texts: &HashMap<u32, String>, label: Option<&str>) -> Option<String> {
    let label = label.filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("NULL"))?;
    texts.get(&rage_core::hash::joaat(&label.to_ascii_lowercase())).cloned()
}

/// `Gallivanter Baller` from the make and name labels; the model name if
/// the game has no text for them.
pub fn title(fields: &Fields, texts: &HashMap<u32, String>) -> String {
    let name = label_text(texts, value(fields, "gameName"));
    let make = label_text(texts, value(fields, "vehicleMakeName"));
    match (make, name) {
        (Some(m), Some(n)) => format!("{m} {n}"),
        (None, Some(n)) => n,
        _ => value(fields, "modelName").unwrap_or_default().to_owned(),
    }
}

/// A vehicle from its `vehicles.meta` fields and what else was found.
pub fn vehicle(fields: Fields, meta_path: &str, found: &Found) -> Vehicle {
    let name = value(&fields, "modelName").unwrap_or_default().to_owned();
    let handling_id = value(&fields, "handlingId").unwrap_or_default().to_owned();
    Vehicle {
        title: title(&fields, &found.texts),
        class: enum_label(value(&fields, "vehicleClass").unwrap_or_default(), "VC_"),
        kind: enum_label(value(&fields, "type").unwrap_or_default(), "VEHICLE_TYPE_"),
        model_path: found.models.get(&name.to_ascii_lowercase()).and_then(|m| m.last()).cloned(),
        older_models: found
            .models
            .get(&name.to_ascii_lowercase())
            .map(|m| m.iter().rev().skip(1).cloned().collect())
            .unwrap_or_default(),
        handling: found.handling.get(&handling_id.to_ascii_uppercase()).cloned().unwrap_or_default(),
        paint: found
            .variations
            .get(&name.to_ascii_lowercase())
            .and_then(|c| paint::pick(c, &found.palette, rage_core::hash::joaat(&name.to_ascii_lowercase()))),
        meta_path: meta_path.to_owned(),
        handling_id,
        name,
        fields,
    }
}

/// What the archives hold for the vehicle list.
#[derive(Default)]
pub struct Found {
    /// `vehicles.meta` files: virtual path and entries, in reading order.
    pub metas: Vec<(String, Vec<Fields>)>,
    /// Handling entries by name.
    pub handling: HashMap<String, Fields>,
    /// Model name (lower case) → virtual paths of its `.yft`, in reading order.
    pub models: HashMap<String, Vec<String>>,
    /// Text label hash → text.
    pub texts: HashMap<u32, String>,
    /// The paint colours (`carcols.ymt`).
    pub palette: Vec<[u8; 3]>,
    /// Colour combinations by model name (`carvariations`).
    pub variations: HashMap<String, Vec<Vec<usize>>>,
}

impl Found {
    fn merge(&mut self, other: Found) {
        self.metas.extend(other.metas);
        self.handling.extend(other.handling);
        for (name, paths) in other.models {
            self.models.entry(name).or_default().extend(paths);
        }
        self.texts.extend(other.texts);
        self.variations.extend(other.variations);
        if !other.palette.is_empty() {
            self.palette = other.palette;
        }
    }

    /// The vehicles, later definitions replacing earlier ones, sorted by name.
    pub fn vehicles(&self) -> Vec<Vehicle> {
        let mut by_name: HashMap<String, Vehicle> = HashMap::new();
        for (path, entries) in &self.metas {
            for fields in entries {
                let v = vehicle(fields.clone(), path, self);
                by_name.insert(v.name.to_ascii_lowercase(), v);
            }
        }
        let mut out: Vec<Vehicle> = by_name.into_values().collect();
        out.sort_by_key(|v| v.name.to_ascii_lowercase());
        out
    }
}

/// The model name of a vehicle model file (`baller2.yft` → `baller2`).
/// High-detail (`_hi`) models and tuning parts in `*_mods.rpf` do not count.
pub fn model_name(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let mut segments = lower.rsplit('/');
    let stem = segments.next()?.strip_suffix(".yft")?;
    let archive = segments.next().unwrap_or("");
    (!stem.ends_with("_hi") && !archive.ends_with("_mods.rpf")).then(|| stem.to_owned())
}

/// The name of a vehicle texture dictionary (`…/vehicles.rpf/reever.ytd`
/// → `reever`): `.ytd` files in a vehicles archive or folder.
pub fn vehicle_dictionary(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let (dir, file) = lower.rsplit_once('/')?;
    let stem = file.strip_suffix(".ytd")?;
    let vehicles = dir.rsplit('/').next().is_some_and(|d| d.starts_with("vehicles") || d.ends_with(".rpf"))
        && dir.contains("vehicles");
    (vehicles && !stem.ends_with("+hi") && !dir.ends_with("_mods.rpf")).then(|| stem.to_owned())
}

/// `txdRelationships` of a `vehicles.meta`: child → parent (lower case).
pub fn parse_txd_parents(xml: &str) -> HashMap<String, String> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return HashMap::new() };
    let text = |n: roxmltree::Node, tag: &str| {
        n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text()).map(|t| t.trim().to_ascii_lowercase())
    };
    doc.descendants()
        .filter(|n| n.has_tag_name("txdRelationships"))
        .flat_map(|l| l.children().filter(|c| c.has_tag_name("Item")))
        .filter_map(|i| Some((text(i, "child")?, text(i, "parent")?)))
        .collect()
}

/// Whether a `.gxt2` belongs to the English (American) text.
pub(super) fn english_text(path: &str) -> bool {
    path.to_ascii_lowercase().contains("/american")
}

/// The metadata files the vehicle list reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MetaFile {
    Vehicles,
    Handling,
    Colours,
    Variations,
}

fn meta_file(name: &str) -> Option<MetaFile> {
    let stem = name.strip_suffix(".meta").or_else(|| name.strip_suffix(".ymt"))?;
    match stem {
        "vehicles" => Some(MetaFile::Vehicles),
        "handling" => Some(MetaFile::Handling),
        "carcols" => Some(MetaFile::Colours),
        "carvariations" => Some(MetaFile::Variations),
        _ => None,
    }
}

fn read_meta(found: &mut Found, file: MetaFile, path: &str, xml: &str) {
    match file {
        MetaFile::Vehicles => found.metas.push((path.to_owned(), parse_vehicles_meta(xml))),
        MetaFile::Handling => found.handling.extend(parse_handling_meta(xml)),
        MetaFile::Colours => {
            let palette = paint::parse_palette(xml);
            if !palette.is_empty() {
                found.palette = palette;
            }
        }
        MetaFile::Variations => found.variations.extend(paint::parse_variations(xml)),
    }
}

/// What one archive file of the game holds.
fn scan_entry(a: &Rpf7, id: EntryId, path: &str, found: &mut Found) {
    let name = a.entry(id).name.to_ascii_lowercase();
    if let Some(model) = model_name(path) {
        found.models.entry(model).or_default().push(path.to_owned());
    } else if let Some(file) = meta_file(&name) {
        if let Ok(xml) = a.read(id).map_err(anyhow::Error::from).and_then(|d| crate::metadata::from_bytes(&d)) {
            read_meta(found, file, path, &xml.text);
        }
    } else if name.ends_with(".gxt2")
        && english_text(path)
        && let Ok(entries) = a.read(id).map_err(anyhow::Error::from).and_then(|d| Ok(rage_formats::gxt2::parse(&d)?))
    {
        found.texts.extend(entries.into_iter().map(|e| (e.hash, e.text)));
    }
}

fn scan_archive(game_dir: &Path, path: &Path, keys: Option<Arc<GtaVKeys>>) -> Found {
    let rel = path.strip_prefix(game_dir).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let mut found = Found::default();
    let Ok(rpf) = Rpf7::open(path, keys) else { return found };
    vfs::walk(&rpf, Rpf7::ROOT, &rel, true, &mut |a, id, p| scan_entry(a, id, p, &mut found), &mut |_| {});
    found
}

/// Reads every archive of the GTA V game in `game_dir` once: the vehicles
/// it defines, base game first and updates last, so their entries win.
pub fn scan(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Found {
    let mut rpfs = Vec::new();
    crate::detect::collect_rpfs(game_dir, &mut rpfs);
    rpfs.sort_by_key(|p| (p.strip_prefix(game_dir).is_ok_and(|r| r.starts_with("update")), p.clone()));
    let parts: Vec<Found> = rpfs.par_iter().map(|p| scan_archive(game_dir, p, keys.clone())).collect();
    let mut found = Found::default();
    for part in parts {
        found.merge(part);
    }
    found
}

/// The vehicles of the GTA V game in `game_dir`, sorted by model name.
pub fn catalogue(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Vec<Vehicle> {
    crate::progress::set("Reading the vehicles", 0, 0);
    let list = scan(game_dir, keys).vehicles();
    crate::progress::clear();
    list
}

/// The headline numbers of a vehicle: key (`speed`, `mass`, `gears`),
/// value, unit.
pub fn stats(v: &Vehicle) -> Vec<(&'static str, String, &'static str)> {
    let number = |name: &str| v.handling_value(name).and_then(|s| s.parse::<f32>().ok());
    let mut out = Vec::new();
    if let Some(speed) = number("fInitialDriveMaxFlatVel") {
        out.push(("speed", format!("{speed:.0}"), "km/h"));
    }
    if let Some(mass) = number("fMass") {
        out.push(("mass", format!("{mass:.0}"), "kg"));
    }
    if let Some(gears) = number("nInitialDriveGears") {
        out.push(("gears", format!("{gears:.0}"), ""));
    }
    out
}

/// A vehicle as the asset explorer shows it.
pub fn asset(v: Vehicle) -> super::Asset {
    let mut ids = vec![("handling".to_owned(), v.handling_id.clone())];
    ids.extend(super::file_rows(v.model_path.as_ref(), &v.meta_path));
    super::Asset {
        game: super::GTA5,
        category: super::Category::Vehicles,
        stats: stats(&v),
        ids,
        title: v.title,
        class: v.class,
        info: v.kind,
        model_path: v.model_path,
        older_models: v.older_models,
        meta_path: v.meta_path,
        fields: v.fields,
        extra: v.handling,
        paint: v.paint,
        name: v.name,
    }
}
