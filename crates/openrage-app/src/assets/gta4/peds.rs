//! Peds of GTA IV: the `peds` section of `peds.ide`, their body parts from
//! `pedVariations.dat` and the drawable dictionaries in `componentpeds.img`.

use super::super::peds::{ped_type, title};
use super::super::vehicles::value;
use super::super::{Asset, Category};
use super::{Files, data, last_of_each_name, split_models};

/// The columns of the `peds` section, as its header names them.
const COLUMNS: [&str; 16] = [
    "model",
    "props",
    "pedtype",
    "animgroup",
    "gesturegroup",
    "gesturephonegroup",
    "facialgroup",
    "visemegroup",
    "flags",
    "animfile",
    "blendshapefile",
    "radio1",
    "radio2",
    "audiotype",
    "firstvoice",
    "lastvoice",
];

/// The player's parts are files of an archive of their own.
const PLAYER: &str = "pc/models/cdimages/playerped.rpf";

/// The kind of ped from its name (`ig_` story, `cs_` cutscene) and its type.
pub fn class(name: &str, kind: &str) -> &'static str {
    let (name, kind) = (name.to_ascii_lowercase(), kind.to_ascii_uppercase());
    if name.starts_with("player") || name.ends_with("multiplayer") {
        "player"
    } else if name.starts_with("ig_") {
        "story"
    } else if name.starts_with("cs_") {
        "cutscene"
    } else if kind.starts_with("GANG_") {
        "gang"
    } else if ["COP", "FIREMAN", "MEDIC"].contains(&kind.as_str()) {
        "service"
    } else if name.starts_with("m_") || name.starts_with("f_") {
        "ambient"
    } else {
        "other"
    }
}

/// The peds `episode` defines.
pub fn of_episode(files: &Files, episode: &str) -> Vec<Asset> {
    let Some((path, text)) = files.text(&format!("{episode}common/data/peds.ide")) else { return Vec::new() };
    let parts = data::parse_ped_parts(&files.text_or_empty(&format!("{episode}common/data/pedVariations.dat")));
    let list = crate::gta4::ide_records(&text, &["peds"])
        .into_iter()
        .map(|(_, row)| {
            let fields = data::named(&COLUMNS, &row);
            let name = row[0].to_owned();
            let kind = value(&fields, "pedtype").unwrap_or_default();
            let (model_path, older_models) = split_models(models(files, episode, &name));
            let parts = parts.get(&name.to_ascii_lowercase()).map(Vec::as_slice).unwrap_or_default();
            Asset {
                category: Category::Peds,
                title: title(&name),
                class: class(&name, kind).to_owned(),
                info: ped_type(kind),
                ids: super::super::file_rows(model_path.as_ref(), &path),
                model_path,
                older_models,
                meta_path: path.clone(),
                fields,
                extra: parts.iter().map(|(part, n)| (part.clone(), n.to_string())).collect(),
                name,
                ..Asset::default()
            }
        })
        .collect();
    last_of_each_name(list)
}

fn models(files: &Files, episode: &str, name: &str) -> Vec<String> {
    if name.eq_ignore_ascii_case("player") {
        let archive = rage_rpf::vfs::find_case_insensitive(files.dir, &format!("{episode}{PLAYER}"));
        return archive.map(|p| format!("{}/player.wft", files.virtual_path(&p))).into_iter().collect();
    }
    files.models(episode, name, &["wdd", "wdr"], "componentpeds")
}
