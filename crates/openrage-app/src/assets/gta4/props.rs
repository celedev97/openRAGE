//! Props of GTA IV: the objects of the `.ide` files in the prop folders
//! (`pc/data/maps/props/…`, the interiors' `int_props` and the generated
//! plants and litter) and what peds carry in their hands (`default.ide`).
//! Buildings, interiors and low-detail stand-ins are left out.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::super::vehicles::Fields;
use super::super::{Asset, Category, Stat};
use super::{Files, data, last_of_each_name, split_models, weapons};

/// The columns of the `objs` section.
const OBJECT: [&str; 16] = [
    "ModelName",
    "TxdName",
    "DrawDistance",
    "Flags",
    "Unknown",
    "bbMin.x",
    "bbMin.y",
    "bbMin.z",
    "bbMax.x",
    "bbMax.y",
    "bbMax.z",
    "bsCentre.x",
    "bsCentre.y",
    "bsCentre.z",
    "bsRadius",
    "Wdd",
];

/// The class of what peds carry.
pub const HAND_HELD: &str = "hand held";

/// The class of the objects in the `.ide` file at `path` (virtual): the folder
/// below `props/` (`roadside`), or the file's name where there is none
/// (`e1 xref`); `None` for files that define no props.
pub fn class(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let (_, rest) = lower.split_once("pc/data/maps/")?;
    let mut segments = rest.strip_suffix(".ide")?.split('/');
    let name = match (segments.next()?, segments.next()) {
        ("props", Some(folder)) => folder,
        ("interiors", Some("int_props")) => "interior",
        ("generic", Some("procobj")) => "generated",
        _ => return None,
    };
    Some(name.replace('_', " "))
}

/// The columns of a record: `anim` and `tobj` records have more than `objs`.
fn columns(section: &str) -> Vec<&'static str> {
    let mut out = OBJECT.to_vec();
    match section {
        "anim" => out.insert(2, "Anim"),
        "tobj" => out.push("Time"),
        "tanm" => {
            out.insert(2, "Anim");
            out.push("Time");
        }
        _ => {}
    }
    out
}

/// Size (from the bounding box) and the distance it is drawn to.
pub fn stats(fields: &Fields) -> Vec<Stat> {
    let number = |name: &str| super::super::vehicles::value(fields, name)?.parse::<f32>().ok();
    let side = |axis: char| Some((number(&format!("bbMax.{axis}"))? - number(&format!("bbMin.{axis}"))?).abs());
    let mut out = Vec::new();
    if let (Some(x), Some(y), Some(z)) = (side('x'), side('y'), side('z')) {
        out.push(("size", format!("{x:.1} × {y:.1} × {z:.1}"), "m"));
    }
    if let Some(far) = number("DrawDistance") {
        out.push(("lod", format!("{far:.0}"), "m"));
    }
    out
}

/// The props `episode` defines.
pub fn of_episode(files: &Files, episode: &str) -> Vec<Asset> {
    let mut list = hand_held(files, episode);
    let mut ides = Vec::new();
    if let Some(maps) = rage_rpf::vfs::find_case_insensitive(files.dir, &format!("{episode}pc/data/maps")) {
        collect_ides(&maps, &mut ides);
    }
    ides.sort();
    for file in ides {
        let path = files.virtual_path(&file);
        let Some(class) = class(&path) else { continue };
        let Ok(text) = std::fs::read(&file) else { continue };
        let set = file.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let source = Definitions { files, episode, path: &path, class: &class, set: &set };
        for (section, row) in
            crate::gta4::ide_records(&String::from_utf8_lossy(&text), &["objs", "tobj", "anim", "tanm"])
        {
            if !crate::gta4::is_lod_model(row[0]) {
                list.push(source.prop(data::named(&columns(&section), &row), row[0]));
            }
        }
    }
    last_of_each_name(list)
}

/// The models of `default.ide` that are no weapons: cups, phones, bags ….
fn hand_held(files: &Files, episode: &str) -> Vec<Asset> {
    let Some((path, text)) = files.text(&format!("{episode}common/data/default.ide")) else { return Vec::new() };
    let infos = ["", episode].map(|e| files.text_or_empty(&format!("{e}common/data/WeaponInfo.xml")));
    let guns: HashSet<String> =
        infos.iter().flat_map(|x| weapons::parse(x)).map(|w| w.model.to_ascii_lowercase()).collect();
    let source = Definitions { files, episode, path: &path, class: HAND_HELD, set: "weapons" };
    crate::gta4::ide_records(&text, &["weap"])
        .into_iter()
        .filter(|(_, row)| !guns.contains(&row[0].to_ascii_lowercase()))
        .map(|(_, row)| source.prop(data::named(&weapons::MODEL_COLUMNS, &row), row[0]))
        .collect()
}

/// A file that defines props.
struct Definitions<'a> {
    files: &'a Files<'a>,
    episode: &'a str,
    path: &'a str,
    class: &'a str,
    /// The group of the file (`bins`), also the name of the archive next to it.
    set: &'a str,
}

impl Definitions<'_> {
    fn prop(&self, fields: Fields, name: &str) -> Asset {
        let (model_path, older_models) = split_models(self.files.models(self.episode, name, &["wdr", "wft"], self.set));
        let fragment = model_path.as_ref().is_some_and(|p| p.to_ascii_lowercase().ends_with(".wft"));
        Asset {
            category: Category::Props,
            name: name.to_owned(),
            title: self.set.to_owned(),
            class: self.class.to_owned(),
            info: if fragment { "fragment" } else { "drawable" }.to_owned(),
            ids: super::super::file_rows(model_path.as_ref(), self.path),
            stats: stats(&fields),
            model_path,
            older_models,
            meta_path: self.path.to_owned(),
            fields,
            ..Asset::default()
        }
    }
}

fn collect_ides(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            collect_ides(&path, out);
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ide")) {
            out.push(path);
        }
    }
}
