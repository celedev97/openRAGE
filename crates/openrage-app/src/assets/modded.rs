//! Which assets a mod changes: the entries the game's `mods` folder replaces
//! (see [`rage_mods::list_changes`]), matched to the assets' model and
//! texture files. Their ready-made pictures show the original, so the asset
//! explorer marks them and offers to render them again.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use rage_crypto::GtaVKeys;
use rage_mods::{Change, ChangeKind, CompareMode};

use super::Asset;

/// Files of a model and its textures (`adder.yft`, `adder_hi.yft`, `adder.ytd`, `adder+hi.ytd`).
/// GTA V's, then GTA IV's.
const MODEL_FILES: [&str; 9] = ["yft", "ydr", "ydd", "ytd", "yld", "wft", "wdr", "wdd", "wtd"];

/// What the mods folder changes, as far as assets go.
#[derive(Debug, Default, Clone)]
pub struct Mods {
    /// Changed model or texture files by their stem (`adder`, lower case,
    /// `_hi`/`+hi` dropped) with the time their mod file was written.
    stems: HashMap<String, SystemTime>,
    /// Folders or archives a mod adds or replaces as a whole (lower case),
    /// with that time: everything below them is changed.
    containers: Vec<(String, SystemTime)>,
    /// Changed files inside a folder named after an asset (peds keep their
    /// parts in `a_m_y_hipster_01/`), by that folder's name.
    folders: HashMap<String, SystemTime>,
}

impl Mods {
    /// Reads what the mods folder of `game_dir` changes (quick comparison:
    /// archive entries by their metadata). Empty without a mods folder.
    pub fn read(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Self {
        let Some(mods) = rage_mods::mods_dir(game_dir) else { return Self::default() };
        let changes = rage_mods::list_changes(game_dir, keys, CompareMode::Quick, &mut |_, _, _| {});
        let files = rage_mods::scan(game_dir);
        let written = |vpath: &str| {
            let lower = vpath.to_ascii_lowercase();
            let file = files.iter().find(|f| {
                let rel = f.rel.to_ascii_lowercase();
                lower == rel || lower.starts_with(&format!("{rel}/"))
            })?;
            std::fs::metadata(mods.join(&file.rel)).and_then(|m| m.modified()).ok()
        };
        Self::from_changes(&changes, written)
    }

    /// The changes in `changes`; `written` tells when the mod file holding a
    /// path was written (the epoch when it cannot).
    pub fn from_changes(changes: &[Change], written: impl Fn(&str) -> Option<SystemTime>) -> Self {
        let mut out = Self::default();
        for c in changes {
            let time = written(&c.vpath).unwrap_or(SystemTime::UNIX_EPOCH);
            out.add(c, time);
        }
        out
    }

    fn add(&mut self, c: &Change, time: SystemTime) {
        let path = c.vpath.to_ascii_lowercase();
        match c.kind {
            ChangeKind::Removed | ChangeKind::IdenticalCopy => return,
            ChangeKind::NewFile | ChangeKind::ReplacedFile => self.containers.push((path.clone(), time)),
            ChangeKind::Added | ChangeKind::Modified if c.is_dir => self.containers.push((path.clone(), time)),
            ChangeKind::Added | ChangeKind::Modified => {}
        }
        let mut segments: Vec<&str> = path.split('/').collect();
        let Some(file) = segments.pop() else { return };
        if let Some(stem) = model_stem(file) {
            keep_newest(&mut self.stems, stem, time);
        }
        if let Some(folder) = segments.last() {
            keep_newest(&mut self.folders, folder.trim_end_matches(".rpf").to_owned(), time);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.stems.is_empty() && self.containers.is_empty() && self.folders.is_empty()
    }

    /// When the mod that changes `asset` was written, if a mod changes it:
    /// its model or textures, or a folder or archive its model lies in.
    pub fn changed(&self, asset: &Asset) -> Option<SystemTime> {
        if !asset.source().mods() {
            return None;
        }
        let model = asset.model_path.as_deref()?.to_ascii_lowercase();
        let file = model.rsplit('/').next().unwrap_or(&model);
        let stem = model_stem(file)?;
        let mut found: Vec<SystemTime> = Vec::new();
        found.extend(self.stems.get(&stem));
        found.extend(self.folders.get(&stem));
        found.extend(
            self.containers.iter().filter(|(c, _)| model.starts_with(&format!("{c}/")) || &model == c).map(|(_, t)| *t),
        );
        found.into_iter().max()
    }
}

fn keep_newest(map: &mut HashMap<String, SystemTime>, key: String, time: SystemTime) {
    let slot = map.entry(key).or_insert(time);
    *slot = (*slot).max(time);
}

/// The asset name a model or texture file belongs to: `adder_hi.yft` →
/// `adder`; `None` for other files.
fn model_stem(file: &str) -> Option<String> {
    let (stem, ext) = file.rsplit_once('.')?;
    if !MODEL_FILES.contains(&ext) {
        return None;
    }
    let stem = stem.strip_suffix("_hi").or_else(|| stem.strip_suffix("+hi")).unwrap_or(stem);
    Some(stem.to_owned())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::assets::Category;

    fn change(vpath: &str, kind: ChangeKind, is_dir: bool) -> Change {
        Change { vpath: vpath.to_owned(), kind, is_dir, size: 0 }
    }

    fn asset(model: &str) -> Asset {
        Asset { category: Category::Vehicles, model_path: Some(model.to_owned()), ..Asset::default() }
    }

    const VEHICLES: &str = "update/x64/dlcpacks/mpsecurity/dlc.rpf/x64/levels/gta5/vehicles/mpsecurity.rpf";

    #[test]
    fn a_changed_model_or_texture_marks_its_asset() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let changes = [
            change(&format!("{VEHICLES}/Reever_hi.yft"), ChangeKind::Modified, false),
            change(&format!("{VEHICLES}/champion+hi.ytd"), ChangeKind::Added, false),
            change(&format!("{VEHICLES}/buffalo4.yft"), ChangeKind::Removed, false),
            change("update/update.rpf/common/data/handling.meta", ChangeKind::Modified, false),
        ];
        let mods = Mods::from_changes(&changes, |_| Some(t));
        assert_eq!(mods.changed(&asset(&format!("{VEHICLES}/reever.yft"))), Some(t));
        assert_eq!(mods.changed(&asset(&format!("{VEHICLES}/champion.yft"))), Some(t));
        // Removed entries and other files mark nothing.
        assert_eq!(mods.changed(&asset(&format!("{VEHICLES}/buffalo4.yft"))), None);
        assert_eq!(mods.changed(&asset(&format!("{VEHICLES}/adder.yft"))), None);
    }

    #[test]
    fn everything_in_a_replaced_or_new_archive_is_changed() {
        let changes = [
            change("update/x64/dlcpacks/addon/dlc.rpf", ChangeKind::NewFile, false),
            change(&format!("{VEHICLES}/extra"), ChangeKind::Added, true),
        ];
        let mods = Mods::from_changes(&changes, |_| None);
        assert!(mods.changed(&asset("update/x64/dlcpacks/addon/dlc.rpf/x64/vehicles.rpf/car.yft")).is_some());
        assert!(mods.changed(&asset(&format!("{VEHICLES}/extra/car.yft"))).is_some());
        assert!(mods.changed(&asset("update/x64/dlcpacks/addone/dlc.rpf/car.yft")).is_none());
        assert!(!mods.is_empty());
    }

    #[test]
    fn only_games_that_load_mods_have_changed_assets() {
        let mods = Mods::from_changes(&[change("mods.rpf", ChangeKind::NewFile, false)], |_| None);
        let of = |game| Asset { game, ..asset("mods.rpf/car.yft") };
        assert!(mods.changed(&of(crate::assets::GTA5)).is_some());
        assert_eq!(mods.changed(&of(crate::assets::Game::Gta6)), None);
    }

    #[test]
    fn a_ped_folder_and_the_newest_mod_count() {
        let (old, new) = (SystemTime::UNIX_EPOCH, SystemTime::UNIX_EPOCH + Duration::from_secs(5));
        let changes = [
            change(
                "x64/models/cdimages/streamedpeds_players.rpf/a_m_y_hipster_01/head_000_r.ytd",
                ChangeKind::Modified,
                false,
            ),
            change("mods_b/a_m_y_hipster_01.ydd", ChangeKind::Modified, false),
        ];
        let mods = Mods::from_changes(&changes, |p| Some(if p.starts_with("mods_b") { new } else { old }));
        let ped = asset("x64/models/cdimages/streamedpeds_players.rpf/a_m_y_hipster_01.ydd");
        assert_eq!(mods.changed(&ped), Some(new));
        assert!(Mods::default().is_empty());
    }

    #[test]
    fn model_stems_drop_the_high_detail_suffix() {
        assert_eq!(model_stem("adder_hi.yft").as_deref(), Some("adder"));
        assert_eq!(model_stem("adder+hi.ytd").as_deref(), Some("adder"));
        assert_eq!(model_stem("w_pi_pistol.ydr").as_deref(), Some("w_pi_pistol"));
        assert_eq!(model_stem("handling.meta"), None);
        assert_eq!(model_stem("noext"), None);
    }
}
