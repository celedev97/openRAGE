//! The Edit actions of the toolbar for folders on disk (not inside archives): a new folder, importing files,
//! replacing a file and renaming a row. Archives have their own in `archive_ops`; these work in the game folder
//! as well as in the mods folder.
//!
//! Importing and replacing copy files like a drop and are recorded in the journal (Undo takes them out again);
//! a new folder and a rename change the folder directly, like moving to the trash.

use std::fs;

use openrage_app::install::{LooseFile, LooseRoot, is_archive_name};

use crate::*;

/// What the selected row on disk allows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    /// The row stands for one file or folder on disk.
    pub(crate) rename: bool,
    /// The row is a file whose content can be replaced (the game's archives never are).
    pub(crate) replace: bool,
}

/// The selected row of a listing on disk and the one path on disk it stands for.
fn selected_path(a: &App) -> Option<(Item, PathBuf)> {
    let listing = a.listing.as_ref().filter(|l| trash_ui::on_disk(l))?;
    let item = listing.items.get(a.selected?)?;
    let mods = a.game_dir.as_deref().and_then(rage_mods::mods_dir);
    match trash_ui::item_paths(listing, item, mods.as_deref()).as_slice() {
        [path] => Some((item.clone(), path.clone())),
        _ => None,
    }
}

pub(crate) fn selection(a: &App) -> Selection {
    let Some((item, path)) = selected_path(a) else { return Selection::default() };
    let replace = path.is_file() && !is_archive_name(&item.name);
    Selection { rename: true, replace }
}

/// Tells the window what the selected row on disk allows.
pub(crate) fn show_selection(ui: &AppWindow) {
    let s = with_app(|a| selection(a));
    ui.set_disk_can_rename(s.rename);
    ui.set_disk_can_replace(s.replace);
}

/// The folder on disk on show, if it can take new files and folders.
fn shown_folder() -> Option<PathBuf> {
    with_app(|a| match a.listing.as_ref().filter(|l| trash_ui::on_disk(l)).map(|l| &l.location) {
        Some(Location::Disk(dir)) => Some(dir.clone()),
        _ => None,
    })
}

/// Whether the folder on show is on disk (the toolbar's actions go here instead of into an archive).
pub(crate) fn active() -> bool {
    shown_folder().is_some()
}

fn needs_edit_mode(ui: &AppWindow) -> bool {
    if !ui.get_edit_mode() || ui.get_busy() {
        ui.set_status("Unlock editing first.".into());
        return true;
    }
    false
}

/// New folder…: asks for the name.
pub(crate) fn ask_new_folder(ui: &AppWindow) {
    let Some(dir) = shown_folder() else { return };
    archive_ops::open_prompt(ui, archive_ops::Prompt::DiskFolder { dir }, "New folder name", "new_folder");
}

/// Rename…: asks for the new name of the selected row.
pub(crate) fn ask_rename(ui: &AppWindow) {
    let Some((item, path)) = with_app(|a| selected_path(a)) else { return };
    archive_ops::open_prompt(ui, archive_ops::Prompt::DiskRename { path }, "Rename to", &item.name);
}

/// Creates the folder `name` in `dir`, then shows it selected.
pub(crate) fn create_folder(ui: &AppWindow, dir: &Path, name: &str) {
    if needs_edit_mode(ui) {
        return;
    }
    let path = dir.join(name);
    let result = if vfs::find_case_insensitive(dir, name).is_some() {
        Err(format!("{name} is there already."))
    } else {
        fs::create_dir(&path).map_err(|e| format!("Could not create {name}: {e}"))
    };
    finish(ui, result.map(|()| (format!("Created folder {name}"), name.to_owned())));
}

/// Renames the file or folder at `path` to `name`, then shows it selected.
pub(crate) fn rename(ui: &AppWindow, path: &Path, name: &str) {
    if needs_edit_mode(ui) {
        return;
    }
    let old = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let result = rename_path(path, name).map(|()| (format!("Renamed {old} to {name}"), name.to_owned()));
    finish(ui, result);
}

/// Renames `path` within its folder; refuses to replace another file (only the case of the name may change).
pub(crate) fn rename_path(path: &Path, name: &str) -> Result<(), String> {
    let Some(dir) = path.parent() else { return Err(format!("{} cannot be renamed.", path.display())) };
    let to = dir.join(name);
    let same = path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name));
    if !same && vfs::find_case_insensitive(dir, name).is_some() {
        return Err(format!("{name} is there already."));
    }
    fs::rename(path, &to).map_err(|e| format!("Could not rename to {name}: {e}"))
}

/// After a new folder or a rename: the tree and the folder again, the row selected; or what went wrong.
fn finish(ui: &AppWindow, result: Result<(String, String), String>) {
    match result {
        Ok((status, select)) => {
            let current = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())).unwrap_or_default();
            drop_ui::show_copied(ui, false, &current, Some(&select));
            ui.set_status(status.into());
        }
        Err(e) => show_error(ui, e),
    }
}

/// Import files…: picks files and copies them like a drop (the dialog asks where).
pub(crate) fn import(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let Some(files) = rfd::FileDialog::new().set_title("Import files").pick_files() else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| drop_ui::files_dropped(&ui, files));
    });
}

/// Where replacing the selected file writes: the folder it is in, below the game or the overlay folder.
pub(crate) fn replace_job(
    listing: &Listing,
    item: &Item,
    source: PathBuf,
    overlay: &str,
) -> Option<drop_ui::FolderJob> {
    let drop_ui::Place::Folder { rel, in_overlay } = drop_ui::place_of(listing, overlay).ok()? else { return None };
    let a_mod = matches!(item.mark, Some(Mark::New | Mark::Replaced));
    let root = if in_overlay || a_mod { LooseRoot::Overlay } else { LooseRoot::Game };
    let files = vec![LooseFile { rel: item.name.clone(), source }];
    Some(drop_ui::FolderJob { root, rel, files, description: format!("Replaced {}", item.name) })
}

/// Replace…: picks a file and writes its content over the selected file (recorded in the journal).
pub(crate) fn replace(ui: &AppWindow) {
    let Some((item, _)) = with_app(|a| selected_path(a).filter(|_| selection(a).replace)) else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let title = format!("Replace {}", item.name);
        let Some(source) = rfd::FileDialog::new().set_title(title).pick_file() else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| replace_with(&ui, &item, source));
    });
}

/// Writes `source` over the selected `item` in the background, then shows it selected.
pub(crate) fn replace_with(ui: &AppWindow, item: &Item, source: PathBuf) {
    if needs_edit_mode(ui) {
        return;
    }
    if audio_replace_ui::replaces_sounds(&item.name, &source) {
        let reason = "audio can only be converted into an .awc inside an archive";
        return show_error(ui, format!("{} was not replaced: {reason}.", item.name));
    }
    let overlay = overlay_name();
    let job = with_app(|a| a.listing.as_ref().and_then(|l| replace_job(l, item, source, overlay)));
    let (Some(job), Some(game_dir)) = (job, game_dir()) else { return };
    let current = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())).unwrap_or_default();
    set_busy(ui, true, format!("Replacing {}…", item.name));
    let weak = ui.as_weak();
    let name = item.name.clone();
    std::thread::spawn(move || {
        let result = job.run(&game_dir);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false, String::new());
            match result {
                Ok(_) => {
                    drop_ui::show_copied(&ui, job.root == LooseRoot::Overlay, &current, Some(&name));
                    ui.set_status(job.description.into());
                }
                Err(e) => show_error(&ui, format!("{} failed: {e:#}", job.description)),
            }
        });
    });
}

#[cfg(test)]
mod tests;
