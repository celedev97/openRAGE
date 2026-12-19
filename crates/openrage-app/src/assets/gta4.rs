//! GTA IV in the asset explorer, with its episodes: The Lost and Damned
//! (`TLAD/`) and The Ballad of Gay Tony (`TBoGT/`). Most definitions are text
//! files next to the archives. An episode brings its own and falls back on
//! the base game's; what both define is listed for each, since they are games
//! of their own (`EPISODIC_1` is another weapon in each).

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail};
use rage_crypto::GtaVKeys;

use super::game::Source;
use super::{Asset, Category, paint};
use crate::gta4::TextureIndex;
use crate::models::LoadedModel;

mod data;
mod peds;
mod props;
#[cfg(test)]
mod tests;
mod vehicles;
mod weapons;

pub struct Gta4;

impl Source for Gta4 {
    fn key(&self) -> &'static str {
        "gta4"
    }

    fn name(&self) -> &'static str {
        "GTA IV"
    }

    fn open(&self, game_dir: &Path) -> Result<Option<Arc<GtaVKeys>>> {
        crate::gta4::register(game_dir)?;
        Ok(None)
    }

    fn catalogue(&self, category: Category, game_dir: &Path, _keys: Option<Arc<GtaVKeys>>) -> Vec<Asset> {
        crate::progress::set("Reading the game's definitions", 0, 0);
        let index = crate::gta4::texture_index(game_dir);
        let game = Files { dir: game_dir, index: &index };
        let mut list: Vec<Asset> = match category {
            Category::Vehicles => EPISODES.iter().flat_map(|e| vehicles::of_episode(&game, e)).collect(),
            Category::Weapons => EPISODES.iter().flat_map(|e| weapons::of_episode(&game, e)).collect(),
            Category::Peds => EPISODES.iter().flat_map(|e| peds::of_episode(&game, e)).collect(),
            Category::Props => EPISODES.iter().flat_map(|e| props::of_episode(&game, e)).collect(),
        };
        // Stable: the base game before the episodes.
        list.sort_by_key(|a| a.name.to_ascii_lowercase());
        crate::progress::clear();
        list
    }

    fn load(&self, game_dir: &Path, _keys: Option<Arc<GtaVKeys>>, asset: &Asset) -> Result<LoadedModel> {
        let Some(path) = &asset.model_path else { bail!("{} has no model", asset.name) };
        let mut model = crate::models::load(game_dir, None, path)?;
        if asset.category == Category::Vehicles {
            let episode = episode_of(path);
            model.paints = vehicles::paints(game_dir, episode, &asset.name);
            model.paint = paint::default_index(&model.paints, asset.hash());
        }
        Ok(model)
    }

    fn dlc<'a>(&self, path: &'a str) -> Option<&'a str> {
        let folder = path.split('/').next()?;
        EPISODES.iter().any(|e| !e.is_empty() && e.trim_end_matches('/').eq_ignore_ascii_case(folder)).then_some(folder)
    }

    /// Both episodes define some names, each for a model of its own.
    fn picture_name(&self, asset: &Asset) -> String {
        match asset.dlc() {
            Some(episode) => format!("{episode}_{}", asset.name),
            None => asset.name.clone(),
        }
    }
}

/// The folders of the base game and the episodes below the game folder.
const EPISODES: [&str; 3] = ["", "TLAD/", "TBoGT/"];

/// The episode (an entry of [`EPISODES`]) a virtual path lies in.
fn episode_of(path: &str) -> &'static str {
    let inside = |e: &&str| !e.is_empty() && path.get(..e.len()).is_some_and(|p| p.eq_ignore_ascii_case(e));
    EPISODES.into_iter().find(|e| inside(e)).unwrap_or_default()
}

/// The game's files while a catalogue is read.
struct Files<'a> {
    dir: &'a Path,
    index: &'a TextureIndex,
}

impl Files<'_> {
    /// The text file at `rel` (any case) with its virtual path.
    fn text(&self, rel: &str) -> Option<(String, String)> {
        let path = rage_rpf::vfs::find_case_insensitive(self.dir, rel)?;
        let data = std::fs::read(&path).ok()?;
        Some((self.virtual_path(&path), String::from_utf8_lossy(&data).into_owned()))
    }

    /// Like [`Self::text`], only the text, empty without the file.
    fn text_or_empty(&self, rel: &str) -> String {
        self.text(rel).map(|(_, t)| t).unwrap_or_default()
    }

    fn virtual_path(&self, path: &Path) -> String {
        path.strip_prefix(self.dir).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    /// The model files named `name` an episode may use: its own, then the base
    /// game's. The first of `extensions` there is counts, and of several
    /// archives those whose name starts with `archive` come first.
    fn models(&self, episode: &str, name: &str, extensions: &[&str], archive: &str) -> Vec<String> {
        let mut found: Vec<((usize, bool, bool), String)> = Vec::new();
        for (img, entry) in self.index.model_files(name) {
            let path = format!("{}/{entry}", self.virtual_path(img));
            let ext = entry.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
            let Some(kind) = extensions.iter().position(|e| *e == ext) else { continue };
            let from = episode_of(&path);
            // The update folder holds changes: the model loader sees to them.
            if (!from.is_empty() && from != episode) || in_update_folder(&path) {
                continue;
            }
            let img = img.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            found.push(((kind, from != episode, !img.starts_with(archive)), path));
        }
        found.sort();
        let best = found.first().map(|((kind, ..), _)| *kind);
        found.into_iter().filter(|((kind, ..), _)| Some(*kind) == best).map(|(_, p)| p).collect()
    }
}

fn in_update_folder(path: &str) -> bool {
    path.split('/').next().is_some_and(|f| f.eq_ignore_ascii_case(rage_mods::overlay::UPDATE_FOLDER))
}

/// `models` (the best first) as an asset keeps them: the first and the others.
fn split_models(mut models: Vec<String>) -> (Option<String>, Vec<String>) {
    if models.is_empty() {
        return (None, models);
    }
    (Some(models.remove(0)), models)
}

/// Keeps the last definition of every name, like the game.
fn last_of_each_name(list: Vec<Asset>) -> Vec<Asset> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Asset> = list.into_iter().rev().filter(|a| seen.insert(a.name.to_ascii_lowercase())).collect();
    out.reverse();
    out
}
