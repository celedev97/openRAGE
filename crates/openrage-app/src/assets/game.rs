//! The games the asset explorer knows. Each has a module of its own that
//! implements [`Source`]; to add one, write that module and give the game a
//! place in [`GAMES`] and an arm in [`source`] (the game itself is
//! [`rage_core::game::Game`]).
//! Everything else (the pages, pictures, packs and caches) asks the game.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use rage_crypto::GtaVKeys;

use rage_core::game::{Game, Gta5Edition};

use super::{Asset, Category};
use crate::models::LoadedModel;

/// What the asset explorer needs to know of a game.
pub trait Source: Sync {
    /// Short name in picture paths, picture packs and settings (`gta5`).
    /// It keeps the pictures of the games apart: never use one twice.
    fn key(&self) -> &'static str;

    /// Name shown to the user (`GTA V`).
    fn name(&self) -> &'static str;

    /// Makes the game's archives readable without a window (`--thumbs`):
    /// registers its formats and returns the GTA V keys if it needs them.
    fn open(&self, game_dir: &Path) -> Result<Option<Arc<GtaVKeys>>>;

    /// The assets of `category`, in the order the page shows them.
    fn catalogue(&self, category: Category, game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Vec<Asset>;

    /// The asset's model, with its textures.
    fn load(&self, game_dir: &Path, keys: Option<Arc<GtaVKeys>>, asset: &Asset) -> Result<LoadedModel>;

    /// The DLC pack or episode a file belongs to, `None` for the base game.
    fn dlc<'a>(&self, path: &'a str) -> Option<&'a str>;

    /// The name of the asset's picture. A game that can hold two assets of one
    /// name in a category must tell them apart here.
    fn picture_name(&self, asset: &Asset) -> String {
        asset.name.clone()
    }

    /// Whether picture packs are published for the game. Without, none is
    /// offered: the pictures are made on this computer.
    fn picture_pack(&self) -> bool {
        false
    }

    /// Whether the game loads a folder of mods, so that assets can be marked
    /// as changed by one.
    fn mods(&self) -> bool {
        true
    }
}

/// GTA V, as the asset explorer names it: its editions share one catalogue
/// and one set of pictures, so assets of either carry this value.
pub const GTA5: Game = Game::Gta5(Gta5Edition::Legacy);

/// Every game with catalogues, in the order the page names them.
pub const GAMES: [Game; 3] = [GTA5, Game::Gta4, Game::Gta6];

/// The module that knows the game, `None` for a game without catalogues.
pub fn source(game: Game) -> Option<&'static dyn Source> {
    match game {
        Game::Gta5(_) => Some(&super::gta5::Gta5),
        Game::Gta4 => Some(&super::gta4::Gta4),
        Game::Gta6 => Some(&super::gta6::Gta6),
        Game::Rdr2 => None,
    }
}

/// The game with catalogues installed in `dir`: GTA IV, GTA V when the
/// folder holds no other game's program (a folder that holds several is none),
/// or GTA VI when it is the only game. GTA V comes as [`GTA5`] whatever its
/// edition.
pub fn game_of(dir: &Path) -> Option<Game> {
    let found = Game::detect(dir);
    // A stray GTA VI program next to another game's is not a second game here.
    let held: Vec<Game> =
        found.candidates().iter().copied().filter(|g| *g != Game::Gta6 || found.candidates().len() == 1).collect();
    if held.contains(&Game::Gta4) {
        Some(Game::Gta4)
    } else if !held.is_empty() && held.iter().all(|g| matches!(g, Game::Gta5(_))) {
        Some(GTA5)
    } else if held == [Game::Gta6] {
        Some(Game::Gta6)
    } else {
        None
    }
}

/// The names of the games with catalogues (`GTA V`), as the page names them.
pub fn supported_games() -> Vec<&'static str> {
    GAMES.into_iter().filter_map(source).map(|s| s.name()).collect()
}

/// Whether the asset explorer has catalogues for the game in `game_dir`.
pub fn supports(game_dir: &Path) -> bool {
    game_of(game_dir).is_some()
}

/// The `category` assets of the game in `game_dir`; none for a game without catalogues.
pub fn catalogue(category: Category, game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Vec<Asset> {
    let Some((game, source)) = game_of(game_dir).and_then(|g| source(g).map(|s| (g, s))) else { return Vec::new() };
    let mut list = source.catalogue(category, game_dir, keys);
    for asset in &mut list {
        (asset.game, asset.category) = (game, category);
    }
    list
}

/// Loads the model of an asset with its textures.
pub fn load(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, asset: &Asset) -> Result<LoadedModel> {
    asset.source().load(game_dir, keys, asset)
}
