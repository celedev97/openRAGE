//! Vehicles of GTA IV: the `cars` section of `vehicles.ide`, `handling.dat`,
//! the colours of `carcols.dat` and the fragments in `vehicles.img`.

use std::path::Path;

use super::super::paint::{self, Paint};
use super::super::vehicles::{Fields, value};
use super::super::{Asset, Category, Stat};
use super::{Files, data, last_of_each_name, split_models};

/// The columns of the `cars` section. The header does not name the 15th.
const COLUMNS: [&str; 16] = [
    "ModelName",
    "TxdName",
    "Type",
    "HandlingId",
    "GameName",
    "Anims",
    "Anims2",
    "Frequency",
    "MaxNumber",
    "WheelRadiusFront",
    "WheelRadiusRear",
    "DefDirtLevel",
    "Swankness",
    "LodMult",
    "Column15",
    "Flags",
];

/// The vehicles `episode` defines.
pub fn of_episode(files: &Files, episode: &str) -> Vec<Asset> {
    let Some((path, text)) = files.text(&format!("{episode}common/data/vehicles.ide")) else { return Vec::new() };
    let mut handling = data::parse_handling(&files.text_or_empty("common/data/handling.dat"));
    if !episode.is_empty() {
        handling.extend(data::parse_handling(&files.text_or_empty(&format!("{episode}common/data/handling.dat"))));
    }
    let texts = data::texts(files, episode);
    let list = crate::gta4::ide_records(&text, &["cars"])
        .into_iter()
        .map(|(_, row)| {
            let fields = data::named(&COLUMNS, &row);
            let name = row[0].to_owned();
            let id = value(&fields, "HandlingId").unwrap_or_default().to_owned();
            let game_name = value(&fields, "GameName").unwrap_or(&name);
            let (model_path, older_models) = split_models(files.models(episode, &name, &["wft", "wdr"], "vehicles"));
            let handling = handling.get(&id.to_ascii_uppercase()).cloned().unwrap_or_default();
            let mut ids = vec![("handling".to_owned(), id)];
            ids.extend(super::super::file_rows(model_path.as_ref(), &path));
            Asset {
                category: Category::Vehicles,
                title: texts
                    .get(&rage_core::hash::joaat(game_name))
                    .cloned()
                    .unwrap_or_else(|| super::super::peds::title(&game_name.to_ascii_lowercase())),
                class: class(&fields).to_owned(),
                info: value(&fields, "Type").unwrap_or_default().to_ascii_lowercase(),
                ids,
                stats: stats(&handling),
                model_path,
                older_models,
                meta_path: path.clone(),
                fields,
                extra: handling,
                paint: None,
                name,
                ..Asset::default()
            }
        })
        .collect();
    let mut list = last_of_each_name(list);
    let colours = Colours::read(files.dir, episode);
    for v in &mut list {
        let paints = colours.paints(&v.name);
        v.paint = paint::default_index(&paints, v.hash()).map(|i| paints[i]);
    }
    list
}

/// The vehicle's type; cars are told apart by their flags and animations,
/// since the game has no classes.
pub fn class(fields: &Fields) -> &str {
    let kind = value(fields, "Type").unwrap_or("other");
    if !kind.eq_ignore_ascii_case("car") {
        return kind;
    }
    let flags = value(fields, "Flags").unwrap_or_default();
    let has = |flag: &str| flags.split('+').any(|f| f == flag);
    if value(fields, "Anims").is_some_and(|a| a.eq_ignore_ascii_case("VEH@BUS")) {
        "bus"
    } else if has("isvan") {
        "van"
    } else if has("big") {
        "truck"
    } else if has("sports") {
        "sports"
    } else {
        kind
    }
}

/// Top speed, mass and gears.
pub fn stats(handling: &Fields) -> Vec<Stat> {
    let number = |name: &str| value(handling, name).and_then(|s| s.parse::<f32>().ok());
    let mut out = Vec::new();
    if let Some(speed) = number("fV") {
        out.push(("speed", format!("{speed:.0}"), "km/h"));
    }
    if let Some(mass) = number("fMass") {
        out.push(("mass", format!("{mass:.0}"), "kg"));
    }
    if let Some(gears) = number("nDriveGears") {
        out.push(("gears", format!("{gears:.0}"), ""));
    }
    out
}

/// What `carcols.dat` says: the colour list and each vehicle's combinations.
struct Colours {
    palette: Vec<[u8; 3]>,
    combinations: std::collections::HashMap<String, Vec<Vec<usize>>>,
}

impl Colours {
    fn read(game: &Path, episode: &str) -> Self {
        let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        let palette = crate::gta4::car_colours(game, episode).into_iter().map(|c| c.map(byte)).collect();
        let mut combinations = std::collections::HashMap::new();
        for text in crate::gta4::carcols(game, episode) {
            combinations.extend(data::parse_combinations(&text));
        }
        Self { palette, combinations }
    }

    fn paints(&self, vehicle: &str) -> Vec<Paint> {
        let Some(combos) = self.combinations.get(&vehicle.to_ascii_lowercase()) else { return Vec::new() };
        let mut out = Vec::new();
        for c in combos {
            let colour = |i: usize| c.get(i).and_then(|&n| self.palette.get(n)).copied();
            let Some(primary) = colour(0) else { continue };
            let paint = Paint {
                primary,
                secondary: colour(1).unwrap_or(primary),
                wheels: None,
                interior: None,
                dashboard: None,
            };
            if !out.contains(&paint) {
                out.push(paint);
            }
        }
        out
    }
}

/// The colour combinations of a vehicle of `episode`.
pub fn paints(game: &Path, episode: &str, vehicle: &str) -> Vec<Paint> {
    Colours::read(game, episode).paints(vehicle)
}
