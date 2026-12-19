//! The search index, search results, and the changes made by mods.

use crate::*;

mod folder_diff;
mod rdr2_names;
mod result_list;

pub(crate) fn start_index_update(ui: &AppWindow) {
    let Some((game_dir, keys, cancel)) = with_app(claim_index_run) else {
        return;
    };
    let weak = ui.as_weak();
    ui.set_index_status("Index: checking…".into());
    ui.set_index_running(true);
    ui.set_index_stopped(false);
    ui.set_index_progress(-1.0);
    std::thread::spawn(move || {
        let current = Arc::clone(&cancel);
        if openrage_app::detect::game_of(&game_dir, &["rdr2"]) == Some(Game::Rdr2) {
            prepare_rdr2(&game_dir, &cancel, &weak);
        }
        let (result, stopped) = run_index_update(&game_dir, keys, &cancel, &weak);
        let text = match result {
            Ok(s) if stopped => format!("Index stopped: {} entries so far", s.entries),
            Ok(s) => format!("Index: {} entries", s.entries),
            Err(e) => failed(format!("Index error: {e}")),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            // The status belongs to the newest run.
            let newest = with_app(|a| {
                let newest = a.index_running.as_ref().is_some_and(|(_, c)| Arc::ptr_eq(c, &current));
                if newest {
                    a.index_running = None;
                }
                newest
            });
            if newest {
                ui.set_index_status(text.into());
                ui.set_index_running(false);
                ui.set_index_stopped(stopped);
            }
        });
    });
}

/// Collects RDR2's file names on first use, before the index reads the archives.
fn prepare_rdr2(game_dir: &Path, cancel: &Arc<AtomicBool>, weak: &Weak<AppWindow>) {
    let status = |text: String, progress: f32| {
        if !cancel.load(Ordering::Relaxed) {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_index_status(text.into());
                ui.set_index_progress(progress);
            });
        }
    };
    let collected = rdr2_names::collect_if_missing(game_dir, cancel, &status);
    // Another game may have been opened meanwhile: its names must stay.
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    register_rdr2(game_dir);
    if collected {
        let dir = game_dir.to_path_buf();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            // What is shown was listed with hashes.
            if with_app(|a| a.game_dir.as_ref() == Some(&dir)) {
                rebuild_tree(&ui);
                let shown = ui.get_address().to_string();
                show_nearest(&ui, shown);
            }
        });
    }
}

/// Lists `path` again, or the nearest folder above it that is still there (a
/// folder listed under its hash has a name now).
fn show_nearest(ui: &AppWindow, path: String) {
    if path.is_empty() {
        navigate(ui, "", false);
        return;
    }
    let parent = path.rsplit_once('/').map_or(String::new(), |(p, _)| p.to_owned());
    navigate_or(ui, &path, false, |_| {}, move |ui, _| show_nearest(ui, parent));
}

type IndexRun = (PathBuf, Option<Arc<GtaVKeys>>, Arc<AtomicBool>);

/// Registers a new index run for the open game; `None` when there is no game or it is being indexed already.
fn claim_index_run(a: &mut App) -> Option<IndexRun> {
    let dir = a.game_dir.clone()?;
    if let Some((running, cancel)) = &a.index_running {
        if *running == dir {
            return None;
        }
        // Another game was opened meanwhile: its index comes first.
        cancel.store(true, Ordering::Relaxed);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    a.index_running = Some((dir.clone(), Arc::clone(&cancel)));
    Some((dir, a.keys.clone(), cancel))
}

/// Updates the index on the calling (worker) thread, reporting to the window; also tells whether it was stopped.
fn run_index_update(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    cancel: &Arc<AtomicBool>,
    weak: &Weak<AppWindow>,
) -> (Result<rage_index::IndexStats, rage_index::IndexError>, bool) {
    let status = |text: String, progress: f32| {
        if !cancel.load(Ordering::Relaxed) {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_index_status(text.into());
                ui.set_index_progress(progress);
            });
        }
    };
    let mut stopped = false;
    let result = update_index(game_dir, keys, cancel, &status, &mut stopped);
    (result, stopped)
}

type StatusFn<'a> = &'a dyn Fn(String, f32);

fn update_index(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    cancel: &Arc<AtomicBool>,
    status: StatusFn,
    stopped: &mut bool,
) -> Result<rage_index::IndexStats, rage_index::IndexError> {
    // One update at a time: a stopped one still writes what it has.
    static UPDATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _updating = UPDATING.lock().unwrap_or_else(|e| e.into_inner());
    let path = index_path(game_dir).ok_or_else(|| std::io::Error::other("no cache directory"))?;
    let mut index = Index::open(&path)?;
    if openrage_app::detect::game_of(game_dir, &["rdr2"]) == Some(Game::Rdr2)
        && let Some(stamp) = openrage_app::paths::rdr2_names(game_dir).and_then(|p| rdr2_names::names_stamp(&p))
    {
        index.set_names_stamp(&stamp)?;
    }
    let mut last = Instant::now();
    let stats = index.update(game_dir, keys, cancel, &mut |p| {
        if last.elapsed() > Duration::from_millis(200) {
            last = Instant::now();
            report_index_progress(p, status);
        }
    })?;
    *stopped = stats.cancelled;
    let due = stats.archives_indexed > 0 || !openrage_app::rpf9::knows_names();
    if !*stopped && due && detect::game_of(game_dir, &["gta6"]) == Some(Game::Gta6) {
        // Names are a help, not needed.
        let _ = openrage_app::rpf9::learn_names(&mut index);
    }
    // Names of models, textures, … so hashes in metadata read as names.
    if let Ok(names) = index.known_names() {
        rage_formats::names::register(names);
    }
    index.stats()
}

fn report_index_progress(p: &rage_index::Progress, status: StatusFn) {
    let part = p.bytes_done as f32 / p.bytes_total.max(1) as f32;
    status(
        format!(
            "Indexing: {:.0} % · {} of {} archives · {} entries",
            (part * 100.0).floor(),
            p.archives_done,
            p.archives_total,
            p.entries
        ),
        part,
    );
}

/// Stops the update of the index; what is read by then stays in it.
pub(crate) fn stop_index_update(ui: &AppWindow) {
    let running = with_app(|a| {
        let (_, cancel) = a.index_running.as_ref()?;
        cancel.store(true, Ordering::Relaxed);
        Some(())
    });
    if running.is_some() {
        openrage_app::rpf9::stop_background();
        ui.set_index_status("Index: stopping…".into());
        ui.set_index_running(false);
    }
}

/// What a search found and whether the index was complete, or why it failed.
pub(crate) type Found = Result<(rage_index::SearchResults, bool), String>;

/// Searches the index in the background and hands the result to `done`, unless a newer search counted by
/// `counter` was started meanwhile. False when no game is open.
pub(crate) fn search_then(
    ui: &AppWindow,
    query: String,
    counter: Arc<AtomicU64>,
    done: impl FnOnce(&AppWindow, String, Found, u128) + Send + 'static,
) -> bool {
    let Some((game_dir, language)) = with_app(|a| a.game_dir.clone().map(|d| (d, a.language.clone()))) else {
        return false;
    };
    let generation = counter.fetch_add(1, Ordering::SeqCst) + 1;
    let loading = loading::work(ui);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _loading = loading;
        let started = Instant::now();
        let found = index_path(&game_dir)
            .ok_or_else(|| "no cache directory".to_owned())
            .and_then(|p| Index::open(&p).map_err(|e| e.to_string()))
            .and_then(|idx| {
                let results = idx.search(&query, 1000, language.as_deref()).map_err(|e| e.to_string())?;
                // What is indexed already can be searched meanwhile.
                let complete = idx.is_complete().unwrap_or(true);
                if !complete && results.hits.is_empty() {
                    return Err("the search index is still being built — please try again in a moment".to_owned());
                }
                Ok((results, complete))
            });
        let ms = started.elapsed().as_millis();
        if counter.load(Ordering::SeqCst) != generation {
            return;
        }
        let _ = weak.upgrade_in_event_loop(move |ui| done(&ui, query, found, ms));
    });
    true
}

/// Searches and lists the results in the main window's file list.
pub(crate) fn start_search(ui: &AppWindow, query: String, record: bool) {
    let counter = with_app(|a| Arc::clone(&a.search_generation));
    ui.set_status(format!("Searching for \"{query}\"…").into());
    search_then(ui, query, counter, move |ui, query, found, ms| match found {
        Ok((results, complete)) => show_search_results(ui, query, results, complete, ms, record),
        Err(e) => show_error(ui, format!("Search failed: {e}")),
    });
}

/// The items of the hits and the line that sums them up.
pub(crate) fn found_items(
    query: &str,
    results: &rage_index::SearchResults,
    complete: bool,
    ms: u128,
) -> (Vec<Item>, String) {
    let mods = with_app(|a| a.overlay.then(|| a.game_dir.as_deref().map(mod_files)).flatten()).unwrap_or_default();
    let items: Vec<Item> = results.hits.iter().map(|h| result_list::hit_item(h, &mods)).collect();
    let summary = result_list::search_summary(query, results, items.len(), complete, ms);
    (items, summary)
}

pub(crate) fn show_search_results(
    ui: &AppWindow,
    query: String,
    results: rage_index::SearchResults,
    complete: bool,
    ms: u128,
    record: bool,
) {
    let (items, summary) = found_items(&query, &results, complete, ms);
    let vpath = format!("?{query}");
    let location = Location::Search { query, summary: summary.clone() };
    let listing = Listing { vpath, origin: Origin::Base, location, items };
    result_list::show_list(ui, listing, summary, record, true);
}

// ---------------------------------------------------------------------------
// Mods

/// The files of the mods folder by their lower-case path in the game.
type ModFiles = std::collections::HashMap<String, rage_mods::ModFileKind>;

fn mod_files(game_dir: &Path) -> ModFiles {
    rage_mods::scan(game_dir).into_iter().map(|f| (f.rel.to_ascii_lowercase(), f.kind)).collect()
}

/// Whether a hit comes from the mods folder: it is one of its files, or inside one (an archive).
fn mod_mark(mods: &ModFiles, vpath: &str) -> Option<Mark> {
    if mods.is_empty() {
        return None;
    }
    let lower = vpath.to_ascii_lowercase();
    let ends = lower.match_indices('/').map(|(i, _)| i).chain(std::iter::once(lower.len()));
    ends.into_iter().find_map(|end| mods.get(&lower[..end])).map(|kind| match kind {
        rage_mods::ModFileKind::Replaces => Mark::Replaced,
        rage_mods::ModFileKind::New => Mark::New,
    })
}

/// Marks the entries of a folder inside a modded archive (added / changed /
/// removed relative to the original). Runs in the background.
pub(crate) fn start_folder_diff(ui: &AppWindow) {
    // GTA IV archives in the update folder: compared with the game's copy.
    if folder_diff::start_gta4(ui) {
        return;
    }
    let Some(job) = with_app(folder_diff::archive_folder) else {
        return;
    };
    let weak = ui.as_weak();
    std::thread::spawn(move || folder_diff::run_archive(job, weak));
}

/// Marks the items of the listing at `vpath` as added, changed or removed
/// (`None`: the whole folder is new), keeping the selection.
pub(crate) fn apply_folder_diff(ui: &AppWindow, vpath: &str, diff: Option<rage_mods::FolderDiff>) {
    let applied = with_app(|a| {
        let l = a.listing.as_mut().filter(|l| l.vpath == vpath)?;
        folder_diff::mark_items(&mut l.items, &diff);
        Some(a.selected.map(|s| l.items[s].name.clone()))
    });
    if let Some(selected) = applied {
        refresh_files(ui, None);
        if let Some(name) = selected {
            folder_diff::reselect(ui, &name);
        }
    }
}

pub(crate) fn start_changes(ui: &AppWindow, record: bool) {
    let Some((game_dir, keys)) = with_app(|a| a.game_dir.clone().map(|d| (d, a.keys.clone()))) else { return };
    if rage_mods::mods_dir(&game_dir).is_none() {
        ui.set_status(format!("This game has no {} folder.", overlay_name()).into());
        return;
    }
    ui.set_status("Comparing mods with the original files…".into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut last = Instant::now();
        let mut changes = rage_mods::list_changes(&game_dir, keys, CompareMode::Quick, &mut |i, n, p| {
            if last.elapsed() > Duration::from_millis(150) {
                last = Instant::now();
                let msg = format!("Comparing {}/{n}: {p}", i + 1);
                let _ = weak.upgrade_in_event_loop(move |ui| ui.set_status(msg.into()));
            }
        });
        // GTA IV: changes made to the game's own files, marked by a leading `!`.
        changes.extend(rage_mods::list_game_changes(&game_dir).into_iter().map(|mut c| {
            c.vpath.insert(0, '!');
            c
        }));
        let ms = started.elapsed().as_millis();
        let _ = weak.upgrade_in_event_loop(move |ui| show_changes(&ui, changes, ms, record));
    });
}

pub(crate) fn show_changes(ui: &AppWindow, changes: Vec<rage_mods::Change>, ms: u128, record: bool) {
    let files = with_app(|a| a.game_dir.as_deref().map(rage_mods::scan).unwrap_or_default());
    let items: Vec<Item> = changes.iter().map(result_list::change_item).collect();
    let summary = result_list::changes_summary(&changes, items.len(), files.len(), ms);
    let vpath = browser::CHANGES_PATH.to_owned();
    let location = Location::Changes { summary: summary.clone() };
    let listing = Listing { vpath, origin: Origin::Base, location, items };
    result_list::show_list(ui, listing, summary, record, false);
}

#[cfg(test)]
mod tests;
