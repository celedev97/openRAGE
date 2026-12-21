//! Changing archives: import, replace, delete, rename, undo, and editing textures.

use crate::*;

mod texture_edit;

/// Exports the selected textures, or all textures of the open dictionary, as DDS or PNG.
pub(crate) fn export_textures(ui: &AppWindow, png: bool) {
    let Some((dict, selected, dict_name)) = with_app(|a| {
        let l = a.listing.as_ref()?;
        let Location::Textures { dict, .. } = &l.location else { return None };
        let name = l.vpath.rsplit('/').next().unwrap_or("textures").trim_end_matches(".ytd").to_owned();
        Some((Arc::clone(dict), marks::picked(a), name))
    }) else {
        return;
    };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let Some(out) = rfd::FileDialog::new().set_title(export_title(png)).pick_folder() else { return };
        let msg = write_textures(&dict, (!selected.is_empty()).then_some(selected.as_slice()), &out, &dict_name, png);
        let _ = weak.upgrade_in_event_loop(move |ui| ui.set_status(msg.into()));
    });
}

/// The title of the folder dialog for exporting textures.
pub(crate) fn export_title(png: bool) -> &'static str {
    if png { "Export textures to PNG" } else { "Export textures to DDS" }
}

/// Writes textures of a dictionary into `out` as DDS or PNG files and says how that went. Without `picked`,
/// all of them go into a subfolder named after the dictionary, like OpenIV does.
pub(crate) fn write_textures(
    dict: &rage_formats::ytd::TextureDictionary,
    picked: Option<&[usize]>,
    out: &Path,
    dict_name: &str,
    png: bool,
) -> String {
    let (out, picked): (PathBuf, Vec<usize>) = match picked {
        Some(picked) => (out.to_path_buf(), picked.to_vec()),
        None => (out.join(dict_name), (0..dict.textures.len()).collect()),
    };
    let mut written = 0;
    let mut problems = Vec::new();
    if let Err(e) = std::fs::create_dir_all(&out) {
        problems.push(e.to_string());
    }
    for i in picked {
        let Some(t) = dict.textures.get(i) else { continue };
        let Some(name) = vfs::safe_relative_path(&t.name) else {
            problems.push(format!("{}: unsafe name", t.name));
            continue;
        };
        let result = if png {
            match t.to_rgba() {
                Some(rgba) => rage_formats::png(t.width, t.height, &rgba)
                    .map_err(|e| e.to_string())
                    .and_then(|b| std::fs::write(out.join(&name).with_extension("png"), b).map_err(|e| e.to_string())),
                None => Err(format!("no PNG decoder for {}", t.format.name())),
            }
        } else {
            std::fs::write(out.join(&name).with_extension("dds"), rage_formats::dds::to_dds(t))
                .map_err(|e| e.to_string())
        };
        match result {
            Ok(()) => written += 1,
            Err(e) => problems.push(format!("{}: {e}", t.name)),
        }
    }
    let mut msg = format!("Exported {written} texture(s) to {}", out.display());
    if let Some(first) = problems.first() {
        msg.push_str(&format!(" — {} problem(s), first: {first}", problems.len()));
    }
    msg
}

// ---------------------------------------------------------------------------
// Editing archives (always in the mods folder)

#[derive(Debug, Clone)]
pub(crate) enum Prompt {
    Rename {
        vpath: String,
    },
    NewFolder {
        dir: String,
    },
    /// A folder on disk: renaming the file or folder at `path`.
    DiskRename {
        path: PathBuf,
    },
    /// A folder on disk: a new folder in `dir`.
    DiskFolder {
        dir: PathBuf,
    },
}

/// Virtual path and name of the selected entry in an archive listing.
pub(crate) fn selected_entry() -> Option<(String, String)> {
    with_app(|a| {
        let l = a.listing.as_ref()?;
        let item = l.items.get(a.selected?)?;
        Some((entry_vpath(l, item)?, item.name.clone()))
    })
}

/// Virtual paths and names of the entries an action on the selection works on: the marked ones, or the selected one.
pub(crate) fn picked_entries() -> Vec<(String, String)> {
    with_app(|a| {
        let Some(l) = a.listing.as_ref() else { return Vec::new() };
        let picked = marks::picked(a);
        picked
            .into_iter()
            .filter_map(|i| l.items.get(i))
            .filter_map(|it| Some((entry_vpath(l, it)?, it.name.clone())))
            .collect()
    })
}

/// The virtual path of an item that can be changed inside an archive listing.
fn entry_vpath(l: &Listing, item: &Item) -> Option<String> {
    match l.location {
        Location::Archive(..) => {
            item.entry?;
        }
        // GTA IV archives: every listed entry (removed ones are shown greyed out).
        Location::Gta4(..) if item.mark != Some(Mark::Removed) => {}
        // RDR2 archives: files and nested archives (folders are only paths).
        Location::Rpf8(..) if item.kind != ItemKind::Dir => {}
        _ => return None,
    }
    Some(browser::join(&l.vpath, &item.name))
}

/// The overlay folder of the current game: `mods`, or `update` for GTA IV.
pub(crate) fn overlay_name() -> &'static str {
    with_app(|a| a.game_dir.as_deref().map(rage_mods::overlay::folder_name)).unwrap_or("mods")
}

/// Whether changes go into the game's own files (GTA IV, when chosen).
pub(crate) fn writes_in_game() -> bool {
    with_app(|a| a.game_dir.clone()).is_some_and(|d| install::write_target(&d) == install::WriteTarget::Game)
}

/// Where changes go, for status texts: the overlay folder's name, or `game`.
pub(crate) fn write_folder() -> &'static str {
    if writes_in_game() { "game" } else { overlay_name() }
}

/// The FusionFix note, when changes go into the update folder without it.
pub(crate) fn overlay_note() -> Option<&'static str> {
    if writes_in_game() {
        return None;
    }
    with_app(|a| a.game_dir.clone()).and_then(|d| openrage_app::gta4::update_folder_note(&d))
}

/// Shows the current write target in every window.
pub(crate) fn show_write_target(ui: &AppWindow) {
    let game = with_app(|a| a.game_dir.clone());
    ui.set_can_write_in_game(game.as_deref().is_some_and(install::can_write_in_game));
    ui.set_write_in_game(writes_in_game());
    editor::set_write_in_game(writes_in_game());
    history::refresh(ui);
}

/// Game files changed in place whose originals are kept.
pub(crate) fn kept_originals() -> Vec<String> {
    with_app(|a| a.game_dir.clone()).and_then(|d| install::originals(&d).ok()).unwrap_or_default()
}

/// Puts every kept original back (History → Restore game files).
pub(crate) fn restore_originals(ui: &AppWindow) {
    let Some(game_dir) = with_app(|a| a.game_dir.clone()) else { return };
    let mut done = 0;
    let mut failed = Vec::new();
    for rel in kept_originals() {
        match install::restore_original(&game_dir, &rel) {
            Ok(_) => done += 1,
            Err(e) => failed.push(format!("{rel}: {e:#}")),
        }
    }
    let current = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())).unwrap_or_default();
    after_mods_change(ui, &current);
    let msg = if failed.is_empty() {
        format!("Restored {done} game files to their originals")
    } else {
        format!("Restored {done} game files; failed: {}", failed.join("; "))
    };
    ui.set_status(msg.into());
    history::refresh(ui);
}

pub(crate) fn open_prompt(ui: &AppWindow, prompt: Prompt, title: &str, value: &str) {
    with_app(|a| a.prompt = Some(prompt));
    ui.set_prompt_title(title.into());
    ui.set_prompt_value(value.into());
    ui.set_prompt_visible(true);
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}

pub(crate) fn prompt_accepted(ui: &AppWindow, text: &str) {
    if !valid_name(text) {
        ui.set_status(format!("\"{text}\" is not a valid name.").into());
        return;
    }
    ui.set_prompt_visible(false);
    match with_app(|a| a.prompt.take()) {
        Some(Prompt::Rename { vpath }) => {
            let to = browser::join(&browser::parent(&vpath).unwrap_or_default(), text);
            let what = format!("Renamed {} to {text}", vpath.rsplit('/').next().unwrap_or(&vpath));
            run_archive_ops(ui, vec![(vpath, OpTarget::Rename(to))], what, Some(text.to_owned()));
        }
        Some(Prompt::NewFolder { dir }) => {
            let path = browser::join(&dir, text);
            run_archive_ops(
                ui,
                vec![(path, OpTarget::Op(Op::CreateDir))],
                format!("Created folder {text}"),
                Some(text.to_owned()),
            );
        }
        Some(Prompt::DiskRename { path }) => disk_edit::rename(ui, &path, text),
        Some(Prompt::DiskFolder { dir }) => disk_edit::create_folder(ui, &dir, text),
        None => {}
    }
}

/// An operation on a virtual path; renames carry the full new virtual path.
pub(crate) enum OpTarget {
    Op(Op),
    Rename(String),
    /// Put the content of this file at the path (read in the background).
    Read(PathBuf),
}

/// The operation an [`OpTarget`] stands for (reads the file of [`OpTarget::Read`]).
fn resolve_op(game_dir: &Path, op: OpTarget) -> anyhow::Result<Op> {
    match op {
        OpTarget::Op(op) => Ok(op),
        OpTarget::Rename(to) => {
            let to = install::split(game_dir, &to).ok_or_else(|| anyhow::anyhow!("invalid target {to}"))?;
            Ok(Op::Rename(to.inner))
        }
        OpTarget::Read(path) => {
            std::fs::read(&path).map(Op::Set).map_err(|e| anyhow::anyhow!("could not read {}: {e}", path.display()))
        }
    }
}

/// Applies operations (grouped per top-level archive) in the background, then refreshes the view.
pub(crate) fn run_archive_ops(
    ui: &AppWindow,
    ops: Vec<(String, OpTarget)>,
    description: String,
    select: Option<String>,
) {
    run_archive_ops_to(ui, ops, description, select, None);
}

/// Like [`run_archive_ops`], at `dest` instead of the write target chosen for the game (`None`):
/// [`install::Dest::Game`] changes the game's own archive in place.
pub(crate) fn run_archive_ops_to(
    ui: &AppWindow,
    ops: Vec<(String, OpTarget)>,
    description: String,
    select: Option<String>,
    dest: Option<install::Dest>,
) {
    let Some((game_dir, keys, current)) =
        with_app(|a| Some((a.game_dir.clone()?, a.keys.clone(), a.listing.as_ref()?.vpath.clone())))
    else {
        return;
    };
    let dest = dest.unwrap_or_else(|| install::Dest::chosen(&game_dir));
    let place = if matches!(dest, install::Dest::Game { .. }) { "game" } else { write_folder() };
    set_busy(ui, true, format!("Writing into the {place} folder…"));
    copy_notice::show(ui, copy_notice::first_copies(&game_dir, ops.iter().map(|(v, _)| v.as_str()), dest));
    let sounds = ops.iter().any(|(vpath, _)| browser::is_audio(vpath));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let started = Instant::now();
        let result = apply_grouped(&game_dir, keys, ops, &description, dest);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false, String::new());
            match result {
                Ok(applied) => {
                    show_applied(&ui, &current, select.as_deref());
                    if sounds {
                        sound_window::reload();
                    }
                    ui.set_status(applied_message(&description, started, applied.created).into());
                }
                Err(e) => show_error(&ui, format!("{description} failed: {e:#}")),
            }
        });
    });
}

/// Applies the operations, grouped per top-level archive (on the calling thread).
fn apply_grouped(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    ops: Vec<(String, OpTarget)>,
    description: &str,
    dest: install::Dest,
) -> anyhow::Result<install::Applied> {
    let mut grouped: Vec<(String, Vec<(String, Op)>)> = Vec::new();
    for (vpath, op) in ops {
        let t = install::split(game_dir, &vpath).ok_or_else(|| anyhow::anyhow!("{vpath} is not inside an archive"))?;
        let op = resolve_op(game_dir, op)?;
        match grouped.iter_mut().find(|(a, _)| a.eq_ignore_ascii_case(&t.archive)) {
            Some((_, list)) => list.push((t.inner, op)),
            None => grouped.push((t.archive, vec![(t.inner, op)])),
        }
    }
    let mut last = None;
    for (archive, list) in grouped {
        last = Some(install::apply_to(game_dir, keys.clone(), &archive, &list, description, dest)?);
    }
    last.ok_or_else(|| anyhow::anyhow!("nothing to do"))
}

/// After a change: the folder again with the mods overlay on, and `select` selected if it is there.
pub(crate) fn show_applied(ui: &AppWindow, current: &str, select: Option<&str>) {
    with_app(|a| a.overlay = true);
    ui.set_mods_available(true);
    ui.set_mods_overlay(true);
    rebuild_tree(ui);
    let target = select.map_or_else(|| current.to_owned(), |name| browser::join(current, name));
    navigate_now(ui, &target, false);
    if select.is_some() && with_app(|a| a.selected.is_none()) {
        navigate_now(ui, current, false);
    }
    refresh_undo(ui);
}

/// The status line after a change: what was done, how long it took, and what to know about it.
fn applied_message(description: &str, started: Instant, created: bool) -> String {
    let mut msg = format!("{description} — {:.2}s", started.elapsed().as_secs_f32());
    if created {
        msg.push_str(&format!(" (archive copied into the {} folder first)", overlay_name()));
    }
    if let Some(note) = overlay_note() {
        msg.push_str(&format!(" — {note}"));
    }
    msg
}

pub(crate) fn archive_import(ui: &AppWindow, dropped: Option<Vec<PathBuf>>) {
    if dropped.is_none() && disk_edit::active() {
        return disk_edit::import(ui);
    }
    if dropped.is_none() && audio_replace_ui::active() {
        return audio_replace_ui::import(ui);
    }
    let Some(dir) = with_app(|a| {
        let l = a.listing.as_ref()?;
        matches!(l.location, Location::Archive(..) | Location::Gta4(..) | Location::Rpf8(..)).then(|| l.vpath.clone())
    }) else {
        ui.set_status("Open a folder inside an archive to import files.".into());
        return;
    };
    if let Some(files) = dropped {
        return import_files(ui, dir, files);
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new().set_title("Import files into the archive").pick_files();
        let Some(files) = picked else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| import_files(&ui, dir, files));
    });
}

/// Imports `files` into the archive folder `dir`; audio for a container is converted instead (see
/// [`audio_replace_ui`]).
fn import_files(ui: &AppWindow, dir: String, files: Vec<PathBuf>) {
    if audio_replace_ui::dropped(ui, &drop_ui::collect(&files).files) {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut ops = Vec::new();
        let mut problems = Vec::new();
        for f in files.iter().filter(|f| f.is_file()) {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match std::fs::read(f) {
                Ok(data) => ops.push((browser::join(&dir, &name), OpTarget::Op(Op::Set(data)))),
                Err(e) => problems.push(format!("{name}: {e}")),
            }
        }
        let description = match ops.len() {
            1 => format!("Imported {}", ops[0].0.rsplit('/').next().unwrap_or_default()),
            n => format!("Imported {n} files"),
        };
        let select = (ops.len() == 1).then(|| ops[0].0.rsplit('/').next().unwrap_or_default().to_owned());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if let Some(p) = problems.first() {
                show_error(&ui, format!("Could not read {p}"));
            }
            if !ops.is_empty() {
                run_archive_ops(&ui, ops, description, select);
            }
        });
    });
}

pub(crate) fn archive_replace(ui: &AppWindow) {
    if disk_edit::active() {
        return disk_edit::replace(ui);
    }
    if audio_replace_ui::active() {
        return audio_replace_ui::replace_selected(ui);
    }
    let Some((vpath, name)) = selected_entry() else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let Some(file) = rfd::FileDialog::new().set_title(format!("Replace {name}")).pick_file() else { return };
        if audio_replace_ui::replaces_sounds(&name, &file) {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                audio_replace_ui::replace_entry(&ui, &vpath, &name, file);
            });
            return;
        }
        let result = std::fs::read(&file);
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(data) => {
                run_archive_ops(&ui, vec![(vpath, OpTarget::Op(Op::Set(data)))], format!("Replaced {name}"), Some(name))
            }
            Err(e) => show_error(&ui, format!("Could not read {}: {e}", file.display())),
        });
    });
}

/// Deletes the marked entries (or the selected one) as one change: one journal entry, undone at once.
pub(crate) fn archive_delete(ui: &AppWindow) {
    if audio_replace_ui::active() {
        return audio_replace_ui::delete_selected(ui);
    }
    let Some((ops, description)) = delete_ops(picked_entries()) else { return };
    run_archive_ops(ui, ops, description, None);
}

/// The operations deleting `entries` (virtual path, name) and what the change is called.
pub(crate) fn delete_ops(entries: Vec<(String, String)>) -> Option<(Vec<(String, OpTarget)>, String)> {
    let description = match entries.as_slice() {
        [] => return None,
        [(_, name)] => format!("Deleted {name}"),
        many => format!("Deleted {} items", many.len()),
    };
    Some((entries.into_iter().map(|(vpath, _)| (vpath, OpTarget::Op(Op::Remove))).collect(), description))
}

/// Shows or hides the Undo button with the newest journal entry.
pub(crate) fn refresh_undo(ui: &AppWindow) {
    history::refresh(ui);
    let newest = with_app(|a| a.game_dir.clone())
        .and_then(|d| rage_mods::mods_dir(&d))
        .and_then(|m| openrage_app::journal::Journal::new(&m).entries().ok())
        .and_then(|e| e.into_iter().next());
    ui.set_can_undo(newest.is_some());
    ui.set_undo_label(newest.map(|e| e.description).unwrap_or_default().into());
}

pub(crate) fn start_undo(ui: &AppWindow) {
    let Some((game_dir, current)) =
        with_app(|a| Some((a.game_dir.clone()?, a.listing.as_ref().map(|l| l.vpath.clone()).unwrap_or_default())))
    else {
        return;
    };
    set_busy(ui, true, "Undoing…".into());
    ui.set_installed_notice(SharedString::new());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = install::undo_last(&game_dir);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false, String::new());
            let msg = match result {
                Ok(Some(e)) => format!("Undone: {}", e.description),
                Ok(None) => "Nothing to undo.".into(),
                Err(e) => failed(format!("Undo failed: {e:#}")),
            };
            rebuild_tree(&ui);
            // The current folder may no longer exist after undoing.
            let mut target = current.clone();
            loop {
                navigate_now(&ui, &target, false);
                let ok = with_app(|a| a.listing.as_ref().is_some_and(|l| l.vpath.eq_ignore_ascii_case(&target)));
                match browser::parent(&target) {
                    Some(p) if !ok => target = p,
                    _ => break,
                }
            }
            refresh_undo(&ui);
            sound_window::reload();
            ui.set_status(msg.into());
        });
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextureAction {
    Replace,
    Add,
    Remove,
}

/// Replaces, adds or removes a texture of the open dictionary and writes the
/// result into the mods folder (in the background).
pub(crate) fn edit_texture(ui: &AppWindow, action: TextureAction) {
    if texture_edit::read_only_textures() {
        let loose = with_app(|a| a.listing.as_ref().is_some_and(browser::is_loose_textures));
        ui.set_status(
            if loose {
                "Textures of loose files can be viewed and extracted, not changed yet."
            } else {
                "Textures inside particle dictionaries (.ypt) can be viewed and extracted, not changed yet."
            }
            .into(),
        );
        return;
    }
    let Some(open) = texture_edit::open_dictionary() else {
        return;
    };
    if action != TextureAction::Add && open.3.is_none() {
        ui.set_status("Select a texture first.".into());
        return;
    }
    let weak = ui.as_weak();
    let options = texture_edit::import_options(ui);
    std::thread::spawn(move || {
        let Some(edit) = texture_edit::pick_edit(action, &open, &options, &weak) else {
            return;
        };
        let (game_dir, keys, ytd, _) = open;
        let owner = browser::texture_owner(&ytd).to_owned();
        let copies = copy_notice::first_copies(&game_dir, [owner.as_str()], install::Dest::chosen(&game_dir));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, true, format!("Writing the changed dictionary into the {} folder…", write_folder()));
            copy_notice::show(&ui, copies);
        });
        let started = Instant::now();
        let result = openrage_app::textures::edit_textures(&game_dir, keys, browser::texture_owner(&ytd), &[edit]);
        let _ = weak.upgrade_in_event_loop(move |ui| texture_edit::show_written(&ui, &result, started, &ytd));
    });
}

#[cfg(test)]
mod tests;
