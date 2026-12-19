//! The navigation bar's areas and the asset explorer: the vehicles, weapons,
//! peds and props of the open game as cards with preview pictures, filters by
//! class and a detail column. Pictures come ready-made (from the picture pack
//! downloaded for the game, or made on this computer into the cache folder);
//! none is rendered while browsing.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context as _;
use openrage_app::assets::paint::{self, Kinds};
use openrage_app::assets::{self, Asset, Category, Game, thumbs};
use rayon::prelude::*;
use slint::{Image, Model, ModelNotify, ModelRc, ModelTracker, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::*;

mod cards;
mod modded;
mod pack;
mod paths;
mod pictures;
#[cfg(test)]
mod tests;

use cards::{CardModel, cached_names, in_pack, picture};
use modded::{ModState, check_mods, current_mods, mod_time, modded_file, picture_state, refresh_cards, stale};

#[cfg(test)]
use pictures::thumbs_args;
pub(crate) use pictures::thumbs_command;
use pictures::{load, make_pictures, start_pictures};

/// Section numbers of the navigation bar (`Sections` in nav.slint): the
/// asset categories follow the vehicles in the order of `Category::ALL`.
const SECTION_FILES: i32 = 0;
const SECTION_VEHICLES: i32 = 10;

/// What the asset explorer shows (asset-state in main.slint).
const STATE_SHOWN: i32 = 0;
const STATE_READING: i32 = 1;
const STATE_NO_MATCH: i32 = 2;
const STATE_UNAVAILABLE: i32 = 3;

/// The categories whose pictures go into the downloadable picture pack (the
/// props are too many: their pictures are made on this computer).
const SHIPPED: [Category; 3] = [Category::Vehicles, Category::Weapons, Category::Peds];

/// The asset category of a section of the navigation bar.
pub(crate) fn category_of(section: i32) -> Option<Category> {
    let index = usize::try_from(section.checked_sub(SECTION_VEHICLES)?).ok()?;
    Category::ALL.get(index).copied()
}

/// What one category's page holds; each keeps its own while switching.
#[derive(Default)]
struct Shelf {
    /// The game the list belongs to; `None` until it was read.
    game: Option<PathBuf>,
    reading: bool,
    list: Arc<Vec<Asset>>,
    /// Classes with their counts, most common first.
    classes: Vec<(String, usize)>,
    /// 0 = all, else index + 1 into `classes`.
    chip: usize,
    /// The DLC packs with their counts, the base game (`None`) first.
    dlcs: Vec<(Option<String>, usize)>,
    /// 0 = all, else index + 1 into `dlcs`.
    dlc: usize,
    search: String,
    /// Indices into `list` of the cards shown.
    shown: Rc<Vec<usize>>,
    /// Index into `shown` of the card whose details are open.
    selected: Option<usize>,
}

#[derive(Default)]
struct State {
    shelves: [Shelf; 4],
    /// The category on screen.
    current: Category,
    /// The open game, if it has catalogues.
    game: Option<Game>,
    stop_pictures: Arc<AtomicBool>,
    /// What the mods folder changes.
    mods: ModState,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The shelf of the category on screen.
fn with_shelf<R>(f: impl FnOnce(&mut Shelf) -> R) -> R {
    with_state(|s| f(&mut s.shelves[s.current.index()]))
}

fn current() -> Category {
    with_state(|s| s.current)
}

pub(crate) fn wire_assets(ui: &AppWindow) {
    ui.set_nav_collapsed(with_app(|a| a.cfg.nav_collapsed.unwrap_or(false)));
    ui.on_nav_collapse_toggled(|folded| {
        if let Err(e) = with_app(|a| {
            a.cfg.nav_collapsed = Some(folded);
            a.cfg.save()
        }) {
            log::warn!("Saving the settings: {e:#}");
        }
    });
    let w = ui.as_weak();
    ui.on_section_chosen(move |s| with_ui(&w, |ui| section_chosen(ui, s)));
    let w = ui.as_weak();
    ui.on_asset_chip_chosen(move |i| with_ui(&w, |ui| chip_chosen(ui, i)));
    let w = ui.as_weak();
    ui.on_asset_dlc_chosen(move |i| with_ui(&w, |ui| dlc_chosen(ui, i)));
    let w = ui.as_weak();
    ui.on_asset_search_edited(move |t| with_ui(&w, |ui| search_edited(ui, &t)));
    let w = ui.as_weak();
    ui.on_asset_card_chosen(move |i| with_ui(&w, |ui| card_chosen(ui, i)));
    let w = ui.as_weak();
    ui.on_asset_show_in_files(move || with_ui(&w, show_in_files));
    let w = ui.as_weak();
    ui.on_asset_open_3d(move || with_ui(&w, open_3d));
    let w = ui.as_weak();
    ui.on_asset_copy(move |t| with_ui(&w, |ui| copy(ui, &t)));
    let w = ui.as_weak();
    ui.on_asset_make_pictures(move || with_ui(&w, make_pictures));
    ui.on_asset_stop_pictures(|| with_state(|s| s.stop_pictures.store(true, Ordering::Relaxed)));
    let w = ui.as_weak();
    ui.on_asset_card_opened(move |i| {
        with_ui(&w, |ui| {
            card_chosen(ui, i);
            open_3d(ui);
        });
    });
    let w = ui.as_weak();
    ui.on_asset_render_again(move || with_ui(&w, modded::render_again));
    let w = ui.as_weak();
    ui.on_asset_render_changed(move || with_ui(&w, modded::render_changed));
    let w = ui.as_weak();
    ui.on_asset_picture_original(move |on| with_ui(&w, |ui| modded::switch_picture(ui, on)));
    paths::wire_paths(ui);
    pack::wire_pack(ui);
    ui.set_asset_games(assets::supported_games().join(", ").into());
}

/// A game was opened: the asset explorer starts over. The navigation bar
/// shows its areas only for games with a catalogue; if one of them is on
/// screen and the new game has none, the file explorer takes its place.
pub(crate) fn game_opened(ui: &AppWindow) {
    let game = with_app(|a| a.game_dir.as_deref().and_then(assets::game_of));
    let available = game.is_some();
    with_state(|s| {
        s.stop_pictures.store(true, Ordering::Relaxed);
        *s = State { current: s.current, game, mods: std::mem::take(&mut s.mods), ..State::default() };
    });
    ui.set_assets_available(available);
    ui.set_asset_game(game.map(Game::key).unwrap_or_default().into());
    pack::game_opened(ui, game);
    ui.set_asset_selected(-1);
    if ui.get_section() >= SECTION_VEHICLES {
        section_chosen(ui, if available { ui.get_section() } else { SECTION_FILES });
    }
}

fn section_chosen(ui: &AppWindow, section: i32) {
    ui.set_section(section);
    let Some(category) = category_of(section) else { return };
    with_state(|s| s.current = category);
    let dir = with_app(|a| a.game_dir.clone());
    let Some((dir, game)) = dir.and_then(|d| assets::game_of(&d).map(|g| (d, g))) else {
        ui.set_asset_state(STATE_UNAVAILABLE);
        return;
    };
    crate::tour::assets::offer(ui);
    pack::shown(ui, game);
    let (fresh, reading) = with_shelf(|s| (s.game.as_deref() == Some(dir.as_path()), s.reading));
    if assets::source(game).is_some_and(|s| s.mods()) {
        check_mods(ui, dir.clone());
    }
    if fresh {
        show_shelf(ui);
    } else if reading {
        ui.set_asset_state(STATE_READING);
    } else {
        read_catalogue(ui, category, dir);
    }
}

/// Puts the current shelf on the page: its chips, search and cards.
fn show_shelf(ui: &AppWindow) {
    ui.set_asset_search(with_shelf(|s| s.search.clone()).into());
    show_chips(ui);
    show_dlcs(ui);
    apply_filter(ui);
}

fn read_catalogue(ui: &AppWindow, category: Category, dir: PathBuf) {
    with_shelf(|s| s.reading = true);
    ui.set_asset_state(STATE_READING);
    ui.set_asset_selected(-1);
    let keys = with_app(|a| a.keys.clone());
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let list = assets::catalogue(category, &dir, keys);
        log::info!("Asset explorer: {} {} in {}", list.len(), category.key(), dir.display());
        let _ = w.upgrade_in_event_loop(move |ui| catalogue_read(&ui, category, dir, list));
    });
}

fn catalogue_read(ui: &AppWindow, category: Category, dir: PathBuf, list: Vec<Asset>) {
    // Another game was opened meanwhile.
    if with_app(|a| a.game_dir.as_deref() != Some(dir.as_path())) {
        return;
    }
    let classes = class_counts(&list);
    let dlcs = dlc_counts(&list);
    with_state(|s| {
        s.shelves[category.index()] =
            Shelf { game: Some(dir), list: Arc::new(list), classes, dlcs, ..Shelf::default() };
    });
    if current() == category {
        show_shelf(ui);
    }
}

/// The classes of `list` and how many each has, most common first.
pub(crate) fn class_counts(list: &[Asset]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for v in list {
        *counts.entry(v.class.as_str()).or_default() += 1;
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().map(|(c, n)| (c.to_owned(), n)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

fn show_chips(ui: &AppWindow) {
    let (chips, chip): (Vec<AssetChip>, usize) = with_shelf(|s| {
        let all = AssetChip { label: "".into(), count: s.list.len() as i32 };
        let chips = std::iter::once(all)
            .chain(s.classes.iter().map(|(c, n)| AssetChip { label: c.into(), count: *n as i32 }))
            .collect();
        (chips, s.chip)
    });
    ui.set_asset_chips(ModelRc::new(VecModel::from(chips)));
    ui.set_asset_chip(chip as i32);
}

/// The DLC packs the assets of `list` come from and how many each brings:
/// the base game first, then the packs by name.
pub(crate) fn dlc_counts(list: &[Asset]) -> Vec<(Option<String>, usize)> {
    let mut counts: HashMap<Option<&str>, usize> = HashMap::new();
    for v in list {
        *counts.entry(v.dlc()).or_default() += 1;
    }
    let mut out: Vec<(Option<String>, usize)> = counts.into_iter().map(|(d, n)| (d.map(str::to_owned), n)).collect();
    out.sort_by(|a, b| a.0.as_deref().map(str::to_lowercase).cmp(&b.0.as_deref().map(str::to_lowercase)));
    out
}

/// The DLC choices: the base game gets an empty name (the page writes "Base game").
fn show_dlcs(ui: &AppWindow) {
    let (dlcs, dlc): (Vec<AssetChip>, usize) = with_shelf(|s| {
        let dlcs = s
            .dlcs
            .iter()
            .map(|(d, n)| AssetChip { label: d.clone().unwrap_or_default().into(), count: *n as i32 })
            .collect();
        (dlcs, s.dlc)
    });
    ui.set_asset_dlcs(ModelRc::new(VecModel::from(dlcs)));
    ui.set_asset_dlc(dlc as i32);
}

fn dlc_chosen(ui: &AppWindow, index: i32) {
    with_shelf(|s| s.dlc = usize::try_from(index).unwrap_or(0));
    ui.set_asset_dlc(index);
    apply_filter(ui);
}

fn chip_chosen(ui: &AppWindow, index: i32) {
    with_shelf(|s| s.chip = usize::try_from(index).unwrap_or(0));
    ui.set_asset_chip(index);
    apply_filter(ui);
}

fn search_edited(ui: &AppWindow, text: &str) {
    with_shelf(|s| s.search = text.trim().to_owned());
    apply_filter(ui);
}

/// Whether `v` matches a search: part of its name or display name, or
/// its hash (`0x…` or decimal).
pub(crate) fn matches(v: &Asset, search: &str) -> bool {
    if search.is_empty() {
        return true;
    }
    let needle = search.to_lowercase();
    if v.name.to_lowercase().contains(&needle) || v.title.to_lowercase().contains(&needle) {
        return true;
    }
    if let Some(long) = v.long_hash() {
        return needle.strip_prefix("0x").and_then(|h| u64::from_str_radix(h, 16).ok()) == Some(long);
    }
    let hash = v.hash();
    let hex = needle.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok());
    hex == Some(hash) || needle.parse::<i64>().is_ok_and(|n| n == i64::from(hash) || n == i64::from(hash as i32))
}

fn apply_filter(ui: &AppWindow) {
    let (list, shown) = with_shelf(|s| {
        let class = s.chip.checked_sub(1).and_then(|i| s.classes.get(i)).map(|(c, _)| c.clone());
        let dlc = s.dlc.checked_sub(1).and_then(|i| s.dlcs.get(i)).map(|(d, _)| d.as_deref());
        let shown: Vec<usize> = (0..s.list.len())
            .filter(|&i| {
                let v = &s.list[i];
                class.as_ref().is_none_or(|c| &v.class == c)
                    && dlc.is_none_or(|d| v.dlc() == d)
                    && matches(v, &s.search)
            })
            .collect();
        s.shown = Rc::new(shown);
        s.selected = None;
        (s.list.clone(), s.shown.clone())
    });
    ui.set_asset_total(list.len() as i32);
    ui.set_asset_state(if shown.is_empty() { STATE_NO_MATCH } else { STATE_SHOWN });
    let mods = current_mods();
    ui.set_asset_cards(ModelRc::new(CardModel::new(list.clone(), shown.clone(), mods.clone())));
    ui.set_asset_selected(-1);
    ui.set_asset_missing_pictures(missing(&list, &shown).len() as i32);
    ui.set_asset_changed_pictures(stale(&list, &shown, mods.as_deref()).len() as i32);
}

/// The shown assets with a model but no picture yet.
fn missing(list: &[Asset], shown: &[usize]) -> Vec<Asset> {
    let Some(first) = shown.first().map(|&i| &list[i]) else { return Vec::new() };
    let cached = cached_names(first.game, first.category);
    shown
        .iter()
        .map(|&i| &list[i])
        .filter(|a| a.model_path.is_some() && !cached.contains(&file_name(a)) && !in_pack(a))
        .cloned()
        .collect()
}

fn file_name(v: &Asset) -> String {
    format!("{}.webp", v.source().picture_name(v).to_ascii_lowercase())
}

/// Where the picture of `v` lies below a picture folder: each game has its own.
fn relative(v: &Asset) -> String {
    thumbs::relative_path(v.game.key(), v.category, &v.source().picture_name(v)).to_string_lossy().replace('\\', "/")
}

fn fields(list: &[(String, String)]) -> ModelRc<AssetField> {
    let rows: Vec<AssetField> =
        list.iter().map(|(k, v)| AssetField { key: k.as_str().into(), value: v.as_str().into() }).collect();
    ModelRc::new(VecModel::from(rows))
}

/// The identifying rows of the detail column (keys are labelled in Slint):
/// the hash of the name, then the asset's own rows (files, handling …).
pub(crate) fn id_rows(v: &Asset) -> Vec<(String, String)> {
    // An entry without a name: only its 64-bit hash is known.
    if let Some(long) = v.long_hash() {
        let mut rows = vec![("hash".to_owned(), format!("0x{long:016X}"))];
        rows.extend(v.ids.iter().cloned());
        return rows;
    }
    let hash = v.hash();
    let mut rows = vec![
        ("hash".to_owned(), format!("0x{hash:08X}")),
        ("unsigned".to_owned(), hash.to_string()),
        ("signed".to_owned(), (hash as i32).to_string()),
    ];
    rows.extend(v.ids.iter().cloned());
    rows
}

fn stat_rows(v: &Asset) -> Vec<AssetStat> {
    v.stats
        .iter()
        .map(|(key, value, unit)| AssetStat {
            label: (*key).into(),
            value: value.as_str().into(),
            unit: (*unit).into(),
        })
        .collect()
}

fn card_chosen(ui: &AppWindow, row: i32) {
    let asset = with_shelf(|s| {
        s.selected = usize::try_from(row).ok().filter(|&r| r < s.shown.len());
        s.selected.map(|r| s.list[s.shown[r]].clone())
    });
    ui.set_asset_selected(if asset.is_some() { row } else { -1 });
    let Some(v) = asset else { return };
    show_detail(ui, &v);
}

fn show_detail(ui: &AppWindow, v: &Asset) {
    ui.set_asset_detail_name(v.name.as_str().into());
    ui.set_asset_detail_has_model(v.model_path.is_some());
    ui.set_asset_detail_title(v.title.as_str().into());
    let tags: Vec<slint::SharedString> = tags(v).into_iter().map(Into::into).collect();
    ui.set_asset_detail_tags(ModelRc::new(VecModel::from(tags)));
    let written = mod_time(current_mods().as_deref(), v);
    ui.set_asset_detail_modded(written.is_some());
    ui.set_asset_detail_picture_state(written.map_or(modded::SHOWS_ORIGINAL, |t| picture_state(v, t)));
    let pic = picture(v, written.is_some());
    ui.set_asset_detail_has_picture(pic.is_some());
    ui.set_asset_detail_picture(pic.unwrap_or_default());
    ui.set_asset_detail_stats(ModelRc::new(VecModel::from(stat_rows(v))));
    ui.set_asset_detail_ids(fields(&paths::plain_rows(id_rows(v))));
    ui.set_asset_detail_files(ModelRc::new(VecModel::from(paths::file_rows(v))));
    ui.set_asset_detail_meta(fields(&v.fields));
    ui.set_asset_detail_handling(fields(&v.extra));
}

/// The tags under the name: class and second tag (once when they are the same).
pub(crate) fn tags(v: &Asset) -> Vec<&str> {
    let mut out: Vec<&str> = vec![&v.class, &v.info];
    out.retain(|t| !t.is_empty());
    out.dedup();
    out
}

fn selected_asset() -> Option<Asset> {
    with_shelf(|s| s.selected.map(|r| s.list[s.shown[r]].clone()))
}

fn show_in_files(ui: &AppWindow) {
    let Some(v) = selected_asset() else { return };
    let path = v.model_path.unwrap_or(v.meta_path);
    ui.set_section(SECTION_FILES);
    show_in_folder(ui, &path);
}

/// Opens the chosen asset in the 3D view as its picture shows it: with the
/// textures beside it, the weapon tints, the paint and, for weapons, the
/// parts at their bones. It loads in the background.
fn open_3d(ui: &AppWindow) {
    let Some(v) = selected_asset().filter(|v| v.model_path.is_some()) else { return };
    let Some((game_dir, keys)) = with_app(|a| a.game_dir.clone().map(|d| (d, a.keys.clone()))) else { return };
    ui.set_status(format!("Opening {} …", v.name).into());
    let loading = crate::loading::work(ui);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = load(&game_dir, keys, &v);
        drop(loading);
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(preview) => show_in_3d(&ui, &v, preview),
            Err(e) => crate::show_error(&ui, format!("Cannot open {}: {e:#}", v.name)),
        });
    });
}

/// Opens a viewer on `preview`, dressed like the picture of `v`.
fn show_in_3d(ui: &AppWindow, v: &Asset, preview: Arc<ModelPreview>) {
    if let Ok(mut look) = preview.look.write() {
        paint::apply(&preview.loaded, &mut look, v.paint, None);
    }
    let path = v.model_path.clone().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    let (icon, tint) = crate::badges::icon(&name, ItemKind::Resource);
    let labels =
        crate::viewer::Labels { heading: name, path, icon: icon.into(), tint, rows: slint::ModelRc::default() };
    crate::viewer::open_posed(ui, crate::viewer::Content::Model(preview), labels, None, None);
    ui.set_status(slint::SharedString::new());
}

fn copy(ui: &AppWindow, text: &str) {
    let msg = match copy_to_clipboard(text) {
        Ok(()) => format!("Copied {text}"),
        Err(e) => format!("Cannot copy to the clipboard: {e}"),
    };
    ui.set_status(msg.into());
}
