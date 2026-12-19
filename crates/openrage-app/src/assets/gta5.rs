//! GTA V (Legacy and Enhanced) in the asset explorer.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use rage_crypto::GtaVKeys;

use super::game::Source;
use super::{Asset, Category, dlc_pack, dress, peds, props, vehicles, weapons};
use crate::models::LoadedModel;

pub struct Gta5;

impl Source for Gta5 {
    fn key(&self) -> &'static str {
        "gta5"
    }

    fn name(&self) -> &'static str {
        "GTA V"
    }

    fn open(&self, _game_dir: &Path) -> Result<Option<Arc<GtaVKeys>>> {
        Ok(crate::load_keys()?)
    }

    fn catalogue(&self, category: Category, game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Vec<Asset> {
        match category {
            Category::Vehicles => vehicles::catalogue(game_dir, keys).into_iter().map(vehicles::asset).collect(),
            Category::Weapons => weapons::catalogue(game_dir, keys),
            Category::Peds => peds::catalogue(game_dir, keys),
            Category::Props => props::catalogue(game_dir, keys),
        }
    }

    fn load(&self, game_dir: &Path, keys: Option<Arc<GtaVKeys>>, asset: &Asset) -> Result<LoadedModel> {
        dress::load(game_dir, keys, asset)
    }

    fn dlc<'a>(&self, path: &'a str) -> Option<&'a str> {
        dlc_pack(path)
    }

    fn picture_pack(&self) -> bool {
        true
    }
}
