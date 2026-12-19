//! The games OpenRAGE opens, and telling them apart by the files of a game folder.
//!
//! [`Game::detect`] is the one place that decides which game a folder holds. It
//! does not guess: a folder with the programs of several games gives
//! [`Detection::Ambiguous`] with every candidate, for the caller to report or
//! ask about.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The program of GTA IV.
pub const GTA4_EXE: &str = "GTAIV.exe";
/// The program of GTA V (Legacy).
pub const GTA5_EXE: &str = "GTA5.exe";
/// The program of GTA V Enhanced.
pub const GTA5_ENHANCED_EXE: &str = "GTA5_Enhanced.exe";
/// The program that marks a Red Dead Redemption 2 installation.
pub const RDR2_EXE: &str = "RDR2.exe";
/// The program in the GTA VI Scarlett build.
pub const GTA6_EXE: &str = "game_scarlett_master.exe";

/// The first four bytes of an RPF9 archive (the format of GTA VI), as a
/// little-endian word. `rage_rpf::Rpf9` holds the same value.
const RPF9_MAGIC: u32 = 0x5250_4639;

/// Which edition of GTA V.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gta5Edition {
    /// The PC version before the 2025 re-release (`GTA5.exe`).
    Legacy,
    /// The re-release (`GTA5_Enhanced.exe`).
    Enhanced,
}

/// A game OpenRAGE opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Game {
    Gta4,
    Gta5(Gta5Edition),
    Rdr2,
    Gta6,
}

/// What a folder holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    /// No known game.
    Unknown,
    /// Exactly one game.
    Found(Game),
    /// The programs of several games: the candidates, in the order GTA IV,
    /// GTA V, RDR2, GTA VI. Nothing is chosen for the caller.
    Ambiguous(Vec<Game>),
}

impl Detection {
    /// The games the folder may hold: none, the one, or the candidates.
    pub fn candidates(&self) -> &[Game] {
        match self {
            Self::Unknown => &[],
            Self::Found(game) => std::slice::from_ref(game),
            Self::Ambiguous(games) => games,
        }
    }

    /// The game, if the folder holds exactly one.
    pub fn game(&self) -> Option<Game> {
        match self {
            Self::Found(game) => Some(*game),
            _ => None,
        }
    }
}

impl Game {
    /// Every game, GTA V in its Legacy edition.
    pub const ALL: [Self; 4] = [Self::Gta4, Self::Gta5(Gta5Edition::Legacy), Self::Rdr2, Self::Gta6];

    /// The games whose program is in `dir`, in the order GTA IV, GTA V, RDR2,
    /// GTA VI. Looks at the program files only, so it is cheap; GTA VI is not
    /// told by its archives here (see [`Game::detect`]).
    pub fn programs(dir: &Path) -> Vec<Self> {
        let mut found = Vec::new();
        if dir.join(GTA4_EXE).is_file() {
            found.push(Self::Gta4);
        }
        if dir.join(GTA5_ENHANCED_EXE).is_file() {
            found.push(Self::Gta5(Gta5Edition::Enhanced));
        } else if dir.join(GTA5_EXE).is_file() {
            found.push(Self::Gta5(Gta5Edition::Legacy));
        }
        if dir.join(RDR2_EXE).is_file() {
            found.push(Self::Rdr2);
        }
        if dir.join(GTA6_EXE).is_file() {
            found.push(Self::Gta6);
        }
        found
    }

    /// What the folder `dir` holds. Games are told by their program; GTA VI is
    /// also told by RPF9 archives when no program of any game is there.
    #[allow(clippy::disallowed_methods)] // the detector is what reads the programs: see clippy.toml
    pub fn detect(dir: &Path) -> Detection {
        let found = Self::programs(dir);
        match found.as_slice() {
            [] if holds_rpf9(dir) => Detection::Found(Self::Gta6),
            [] => Detection::Unknown,
            [one] => Detection::Found(*one),
            _ => Detection::Ambiguous(found),
        }
    }

    /// The Steam folder `Grand Theft Auto IV` keeps the game in its `GTAIV`
    /// subfolder: that subfolder when `dir` is the outer one, else `dir`.
    pub fn normalize_dir(dir: &Path) -> PathBuf {
        let inner = dir.join("GTAIV");
        if !dir.join(GTA4_EXE).is_file() && inner.join(GTA4_EXE).is_file() { inner } else { dir.to_owned() }
    }

    /// Name shown to the user: `GTA V Enhanced`, `GTA V`, `GTA IV`, `RDR2`, `GTA VI`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Gta4 => "GTA IV",
            Self::Gta5(Gta5Edition::Legacy) => "GTA V",
            Self::Gta5(Gta5Edition::Enhanced) => "GTA V Enhanced",
            Self::Rdr2 => "RDR2",
            Self::Gta6 => "GTA VI",
        }
    }

    /// Short lower-case name for settings and paths (`gta4`, `gta5`, `rdr2`, `gta6`);
    /// both editions of GTA V share one.
    pub fn key(self) -> &'static str {
        match self {
            Self::Gta4 => "gta4",
            Self::Gta5(_) => "gta5",
            Self::Rdr2 => "rdr2",
            Self::Gta6 => "gta6",
        }
    }

    /// The programs that mark the game, the preferred one first.
    pub fn executables(self) -> &'static [&'static str] {
        match self {
            Self::Gta4 => &[GTA4_EXE],
            Self::Gta5(Gta5Edition::Legacy) => &[GTA5_EXE],
            Self::Gta5(Gta5Edition::Enhanced) => &[GTA5_ENHANCED_EXE, GTA5_EXE],
            Self::Rdr2 => &[RDR2_EXE],
            Self::Gta6 => &[GTA6_EXE],
        }
    }

    /// The overlay folder the game's mod loader reads: `update` for GTA IV,
    /// `lml/replace` for RDR2, `mods` otherwise.
    pub fn overlay_folder(self) -> &'static str {
        match self {
            Self::Gta4 => "update",
            Self::Rdr2 => "lml/replace",
            Self::Gta5(_) | Self::Gta6 => "mods",
        }
    }
}

/// The first of `games` in the order of `keys` (see [`Game::key`]): where
/// older code asked "is it X, else is it Y" in a fixed order, this keeps that
/// order for a folder that holds the programs of several games.
pub fn prefer(games: &[Game], keys: &[&str]) -> Option<Game> {
    keys.iter().find_map(|k| games.iter().copied().find(|g| g.key() == *k))
}

/// Whether `dir` holds an RPF9 archive: `common.rpf`, or any `.rpf` in it.
fn holds_rpf9(dir: &Path) -> bool {
    if file_is_rpf9(&dir.join("common.rpf")) {
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else { return false };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf")))
        .any(|p| file_is_rpf9(&p))
}

fn file_is_rpf9(path: &Path) -> bool {
    let mut head = [0u8; 4];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && u32::from_le_bytes(head) == RPF9_MAGIC
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: Game = Game::Gta5(Gta5Edition::Legacy);
    const ENHANCED: Game = Game::Gta5(Gta5Edition::Enhanced);

    #[test]
    fn names_keys_and_programs_are_fixed_per_game() {
        let names: Vec<_> = [Game::Gta4, LEGACY, ENHANCED, Game::Rdr2, Game::Gta6].map(Game::name).into();
        assert_eq!(names, ["GTA IV", "GTA V", "GTA V Enhanced", "RDR2", "GTA VI"]);
        let keys: Vec<_> = Game::ALL.map(Game::key).into();
        assert_eq!(keys, ["gta4", "gta5", "rdr2", "gta6"]);
        assert_eq!(ENHANCED.key(), LEGACY.key());
        assert_eq!(ENHANCED.executables(), [GTA5_ENHANCED_EXE, GTA5_EXE]);
        assert_eq!(Game::Gta4.overlay_folder(), "update");
        assert_eq!(Game::Rdr2.overlay_folder(), "lml/replace");
        assert_eq!(LEGACY.overlay_folder(), "mods");
        assert_eq!(Game::Gta6.overlay_folder(), "mods");
    }

    #[test]
    fn rpf9_magic_is_the_text_9fpr() {
        assert_eq!(RPF9_MAGIC.to_le_bytes(), *b"9FPR");
    }

    #[test]
    fn prefer_keeps_the_order_asked_for() {
        let both = [Game::Gta4, LEGACY];
        assert_eq!(prefer(&both, &["gta5", "gta4"]), Some(LEGACY));
        assert_eq!(prefer(&both, &["gta4", "gta5"]), Some(Game::Gta4));
        assert_eq!(prefer(&both, &["rdr2"]), None);
        assert_eq!(prefer(&[], &["gta4"]), None);
    }

    #[test]
    fn no_detection_has_no_candidates() {
        assert_eq!(Detection::Unknown.candidates(), []);
        assert_eq!(Detection::Found(Game::Rdr2).candidates(), [Game::Rdr2]);
    }
}
