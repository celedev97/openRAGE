//! The asset explorer's catalogues: the vehicles, weapons, peds and props a
//! game defines, read from its own metadata files, and the preview pictures
//! made from their models ahead of time.

pub mod dress;
pub mod game;
pub mod gta4;
pub mod gta5;
pub mod gta6;
pub mod modded;
pub mod packs;
pub mod paint;
pub mod peds;
pub mod props;
mod scan;
pub mod thumbs;
pub mod tint;
pub mod vehicles;
pub mod weapons;

#[cfg(test)]
mod tests;

pub use game::{GAMES, GTA5, catalogue, game_of, load, source, supported_games, supports};
pub use rage_core::game::Game;

/// The DLC pack a file of GTA V belongs to: the folder name after `dlcpacks/`
/// (`mpchristmas2017`), or `None` for the base game and its updates.
pub fn dlc_pack(path: &str) -> Option<&str> {
    let lower = path.to_ascii_lowercase();
    let start = lower.find("dlcpacks/")? + "dlcpacks/".len();
    let len = path[start..].find('/').unwrap_or(path.len() - start);
    Some(&path[start..start + len]).filter(|name| !name.is_empty())
}

/// The kinds of asset the explorer lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Category {
    #[default]
    Vehicles,
    Weapons,
    Peds,
    Props,
}

impl Category {
    /// Folder and command-line name (`vehicles`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Vehicles => "vehicles",
            Self::Weapons => "weapons",
            Self::Peds => "peds",
            Self::Props => "props",
        }
    }

    /// The category named `key`, as [`Self::key`] spells it.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    /// Every category, in the order of the navigation bar.
    pub const ALL: [Self; 4] = [Self::Vehicles, Self::Weapons, Self::Peds, Self::Props];

    /// Its place in [`Self::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// A headline number of the detail column: key (labelled in the UI), value, unit.
pub type Stat = (&'static str, String, &'static str);

/// One entry of a catalogue as the asset explorer shows it, whatever its kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    /// The game it belongs to; its pictures are kept under that game's name.
    pub game: Game,
    pub category: Category,
    /// The game's name of it (`adder`, `WEAPON_PISTOL`, `a_m_y_hipster_01`).
    pub name: String,
    /// Display name (from the game's text where there is one).
    pub title: String,
    /// What the filter chips sort by (`super`, `pistol`, `ambient`, `roadside`).
    pub class: String,
    /// A second short tag (`car`, `bullet`, `civmale`).
    pub info: String,
    /// Virtual path of its model, if found: the newest.
    pub model_path: Option<String>,
    /// Models of the same name read before it, the latest first.
    pub older_models: Vec<String>,
    /// Virtual path of the file that defines it.
    pub meta_path: String,
    /// Detail rows after the hashes (`handling`, `model`, `meta` …), keys
    /// labelled in the UI.
    pub ids: Vec<(String, String)>,
    /// Headline numbers.
    pub stats: Vec<Stat>,
    /// The simple fields of its definition, in file order.
    pub fields: Vec<(String, String)>,
    /// A second table (vehicles: handling; weapons: components).
    pub extra: Vec<(String, String)>,
    /// Vehicles: the paint of the preview picture.
    pub paint: Option<paint::Paint>,
}

impl Default for Asset {
    fn default() -> Self {
        Self {
            game: GTA5,
            category: Category::default(),
            name: String::new(),
            title: String::new(),
            class: String::new(),
            info: String::new(),
            model_path: None,
            older_models: Vec::new(),
            meta_path: String::new(),
            ids: Vec::new(),
            stats: Vec::new(),
            fields: Vec::new(),
            extra: Vec::new(),
            paint: None,
        }
    }
}

impl Asset {
    /// The game's hash of its name (`joaat`, lower case). A name that is only
    /// known as its hash (`hash_0E0E822D`) is that hash.
    pub fn hash(&self) -> u32 {
        let known = self.name.strip_prefix("hash_").filter(|digits| digits.len() == 8);
        known
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .unwrap_or_else(|| rage_core::hash::joaat(&self.name.to_ascii_lowercase()))
    }

    /// The 64-bit hash a name stands for that is only known as it
    /// (`hash_0123456789ABCDEF`, GTA VI's entries without a name). Its 32-bit
    /// name hash is not known: [`Asset::hash`] is then only that of the text.
    pub fn long_hash(&self) -> Option<u64> {
        let digits = self.name.strip_prefix("hash_").filter(|digits| digits.len() == 16)?;
        u64::from_str_radix(digits, 16).ok()
    }

    /// The DLC pack or episode it comes from (see [`game::Source::dlc`]): that
    /// of the file that defines it, else that of its model (props without an
    /// archetype).
    pub fn dlc(&self) -> Option<&str> {
        let path =
            if self.meta_path.is_empty() { self.model_path.as_deref().unwrap_or_default() } else { &self.meta_path };
        self.source().dlc(path)
    }

    /// The module that knows its game.
    pub fn source(&self) -> &'static dyn game::Source {
        source(self.game).expect("an asset belongs to a game with catalogues")
    }

    /// Its model files, the newest first.
    pub fn models(&self) -> impl Iterator<Item = &String> {
        self.model_path.iter().chain(&self.older_models)
    }
}

/// The detail rows for the model and the defining file (when known).
pub(crate) fn file_rows(model: Option<&String>, meta: &str) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = model.map(|p| ("model".to_owned(), p.clone())).into_iter().collect();
    if !meta.is_empty() {
        rows.push(("meta".to_owned(), meta.to_owned()));
    }
    rows
}

/// `VC_OFF_ROAD` → `off road`, `VEHICLE_TYPE_CAR` → `car`: an enum value
/// without its prefix, in lower case.
pub fn enum_label(value: &str, prefix: &str) -> String {
    value.strip_prefix(prefix).unwrap_or(value).to_ascii_lowercase().replace('_', " ")
}
