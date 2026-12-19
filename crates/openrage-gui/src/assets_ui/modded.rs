//! Assets a mod changes: found in the background when an asset page opens
//! (again whenever the mods folder changed), marked on their cards and
//! rendered again on request into a folder of their own.

use std::time::SystemTime;

use openrage_app::assets::modded::Mods;

use super::*;

/// What the mods folder held when it was last read: its files with their
/// sizes and times. Reading the changes again is needed when this differs.
fn signature(game_dir: &Path) -> Vec<(String, u64, Option<SystemTime>)> {
    let Some(mods) = rage_mods::mods_dir(game_dir) else { return Vec::new() };
    rage_mods::scan(game_dir)
        .into_iter()
        .map(|f| {
            let time = std::fs::metadata(mods.join(&f.rel)).and_then(|m| m.modified()).ok();
            (f.rel, f.size, time)
        })
        .collect()
}

/// What is known about the mods of the open game.
#[derive(Default)]
pub(super) struct ModState {
    game: Option<PathBuf>,
    signature: Vec<(String, u64, Option<SystemTime>)>,
    reading: bool,
    pub(super) mods: Option<Arc<Mods>>,
}

/// Reads what the mods folder of `dir` changes, unless that is known and
/// the folder did not change since; the page follows when it is done.
pub(super) fn check_mods(ui: &AppWindow, dir: PathBuf) {
    let known = with_state(|s| {
        let m = &mut s.mods;
        // A reading of another game may still run: it is dropped when it ends.
        if m.game.as_deref() != Some(dir.as_path()) {
            *m = ModState { game: Some(dir.clone()), ..ModState::default() };
        }
        if m.reading {
            return None;
        }
        m.reading = true;
        Some(m.signature.clone())
    });
    let Some(known) = known else { return };
    let keys = with_app(|a| a.keys.clone());
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let now = signature(&dir);
        let read = (now != known).then(|| Arc::new(Mods::read(&dir, keys)));
        let _ = w.upgrade_in_event_loop(move |ui| mods_read(&ui, &dir, now, read));
    });
}

fn mods_read(ui: &AppWindow, dir: &Path, signature: Vec<(String, u64, Option<SystemTime>)>, read: Option<Arc<Mods>>) {
    let changed = with_state(|s| {
        let m = &mut s.mods;
        if m.game.as_deref() != Some(dir) {
            return false;
        }
        m.reading = false;
        m.signature = signature;
        let Some(read) = read else { return false };
        log::info!(
            "Asset explorer: the mods folder changes {} model files",
            if read.is_empty() { "no" } else { "some" }
        );
        m.mods = Some(read);
        true
    });
    if changed {
        refresh_cards(ui);
    }
}

pub(super) fn current_mods() -> Option<Arc<Mods>> {
    with_state(|s| s.mods.mods.clone())
}

/// When the mod changing `v` was written, if one does.
pub(super) fn mod_time(mods: Option<&Mods>, v: &Asset) -> Option<SystemTime> {
    mods?.changed(v)
}

/// The picture of `v` rendered with its mod, if there is one.
pub(super) fn modded_file(v: &Asset) -> Option<PathBuf> {
    Some(thumbs::modded_root()?.join(relative(v))).filter(|p| p.is_file())
}

/// Where the picture with the mod waits while the original is chosen.
fn parked_path(v: &Asset) -> Option<PathBuf> {
    Some(thumbs::modded_root()?.join(format!("{}.parked", relative(v))))
}

/// When `file` was written, if it is there.
fn written_at(file: Option<PathBuf>) -> Option<SystemTime> {
    file.and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok())
}

/// Whether the picture rendered with the mod is newer than the mod.
pub(super) fn picture_current(v: &Asset, written: SystemTime) -> bool {
    written_at(modded_file(v)).is_some_and(|made| made >= written)
}

/// Which picture an asset a mod changes shows (`picture-state` in assets.slint).
pub(super) const SHOWS_ORIGINAL: i32 = 0;
pub(super) const SHOWS_MOD: i32 = 1;
pub(super) const ORIGINAL_CHOSEN: i32 = 2;

/// What the picture of `v`, which a mod written at `written` changes, shows:
/// the mod (rendered after it), the original by choice (a picture with this
/// mod is parked), or the original because none was rendered yet.
pub(super) fn picture_state(v: &Asset, written: SystemTime) -> i32 {
    if picture_current(v, written) {
        SHOWS_MOD
    } else if written_at(parked_path(v)).is_some_and(|made| made >= written) {
        ORIGINAL_CHOSEN
    } else {
        SHOWS_ORIGINAL
    }
}

/// Moves the selected asset's picture with the mod aside (`to_parked`) or
/// back; the shipped picture is never touched, so the card shows it again.
pub(super) fn switch_picture(ui: &AppWindow, to_parked: bool) {
    let Some(v) = selected_asset() else { return };
    let (Some(active), Some(parked)) = (thumbs::modded_root().map(|r| r.join(relative(&v))), parked_path(&v)) else {
        return;
    };
    let (from, to) = if to_parked { (active, parked) } else { (parked, active) };
    if let Err(e) = std::fs::rename(&from, &to) {
        log::warn!("Switching the picture of {}: {e}", v.name);
    }
    refresh_cards(ui);
}

/// The shown assets a mod changes whose picture does not show the mod yet.
pub(super) fn stale(list: &[Asset], shown: &[usize], mods: Option<&Mods>) -> Vec<Asset> {
    shown
        .iter()
        .map(|&i| &list[i])
        .filter(|v| v.model_path.is_some() && mod_time(mods, v).is_some_and(|t| picture_state(v, t) == SHOWS_ORIGINAL))
        .cloned()
        .collect()
}

/// The cards and counts again (after the mods were read or pictures made),
/// keeping the open details.
pub(super) fn refresh_cards(ui: &AppWindow) {
    let (list, shown, selected) = with_shelf(|s| (s.list.clone(), s.shown.clone(), s.selected));
    if list.is_empty() {
        return;
    }
    let mods = current_mods();
    ui.set_asset_cards(ModelRc::new(CardModel::new(list.clone(), shown.clone(), mods.clone())));
    ui.set_asset_missing_pictures(missing(&list, &shown).len() as i32);
    ui.set_asset_changed_pictures(stale(&list, &shown, mods.as_deref()).len() as i32);
    if let Some(row) = selected {
        show_detail(ui, &list[shown[row]]);
    }
}

/// Renders the selected asset's picture again, with its mod.
pub(super) fn render_again(ui: &AppWindow) {
    let Some(v) = selected_asset().filter(|v| v.model_path.is_some()) else { return };
    let Some(root) = thumbs::modded_root() else { return };
    if let Some(parked) = parked_path(&v).filter(|p| p.is_file()) {
        let _ = std::fs::remove_file(parked);
    }
    start_pictures(ui, vec![v], root);
}

/// Renders the pictures of every shown asset whose mod they do not show yet
/// (leaving out those set back to the original).
pub(super) fn render_changed(ui: &AppWindow) {
    let Some(root) = thumbs::modded_root() else { return };
    let mods = current_mods();
    let todo = with_shelf(|s| stale(&s.list, &s.shown, mods.as_deref()));
    start_pictures(ui, todo, root);
}
