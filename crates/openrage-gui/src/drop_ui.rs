//! Files dropped on the file list: a dialog asks whether to copy them into the
//! place shown or to the same path in the overlay folder, then copies them in
//! the background (recorded in the journal, so Undo takes them out again).
//!
//! Drops arrive through the list's `DropArea` (Slint's own drag and drop, and
//! the testing backend) and, from other applications, as winit window events
//! (one per file, collected into one drop). Both end in [`files_dropped`].

use std::fs;
use std::rc::Rc;

use openrage_app::install::{Dest, LooseFile, LooseRoot, is_archive_name};

use crate::*;

/// The place shown in the file list, as a drop sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// A folder on disk: `rel` below the game folder, or below the overlay folder when `in_overlay`.
    Folder { rel: String, in_overlay: bool },
    /// A folder inside an archive; `in_overlay` when the archive is a copy in the overlay folder.
    Archive { vpath: String, in_overlay: bool },
}

/// Where one of the dialog's choices copies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// Loose files into a folder of the game or of the overlay folder.
    Folder { root: LooseRoot, rel: String },
    /// Entries into the archive folder at this virtual path: the game's own archive, changed in place
    /// (`in_game`), or the archive's copy in the overlay folder.
    Archive { vpath: String, in_game: bool },
}

/// One choice of the dialog: the place as shown, and where it copies to or why it is not offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) shown: String,
    pub(crate) target: Result<Target, String>,
}

/// The two choices of a drop: "Copy here" and "Copy to the mods folder".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub(crate) here: Choice,
    pub(crate) mods: Choice,
}

/// What a drop needs to know about the open game.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GameKind {
    /// The overlay folder's name (`mods`, `update`, `lml/replace`).
    pub(crate) overlay: &'static str,
    /// The game the folder holds (RDR2 mirrors archives instead of folders).
    pub(crate) game: openrage_app::batch::Game,
    /// GTA IV, changes written into the game's own files (originals kept).
    pub(crate) writes_in_game: bool,
}

/// The files of a drop (folders walked) and what the dialog says about them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Dropped {
    pub(crate) files: Vec<LooseFile>,
    /// The dropped names themselves (files and folders), in order.
    pub(crate) top: Vec<String>,
    pub(crate) folders: usize,
    /// Dropped paths that are neither a file nor a folder (or cannot be read).
    pub(crate) skipped: Vec<String>,
}

/// A drop waiting for the dialog's answer.
pub(crate) struct Pending {
    files: Vec<LooseFile>,
    what: String,
    offer: Offer,
    /// The row to select afterwards: the one dropped file.
    select: Option<String>,
    /// Instead of the files: an entry and its new content (an audio container with new sounds).
    replace: Option<(String, Vec<u8>)>,
}

impl Pending {
    /// Writes `data` over the entry `name` of the place instead of copying files, then selects the row `select`.
    pub(crate) fn replacing(what: String, offer: Offer, name: String, data: Vec<u8>, select: Option<String>) -> Self {
        Self { files: Vec::new(), what, offer, select, replace: Some((name, data)) }
    }
}

const RDR2_LOOSE: &str = "Red Dead Redemption 2 loads only files of its archives from lml/replace.";

/// The overlay folder's own path below `vpath`, if `vpath` lies in it (`mods/x64/data` → `x64/data`).
pub(crate) fn strip_overlay(vpath: &str, overlay: &str) -> Option<String> {
    let segs: Vec<&str> = vpath.split('/').filter(|s| !s.is_empty()).collect();
    let head: Vec<&str> = overlay.split('/').collect();
    let inside = segs.len() >= head.len() && segs.iter().zip(&head).all(|(a, b)| a.eq_ignore_ascii_case(b));
    inside.then(|| segs[head.len()..].join("/"))
}

/// The place a drop on the file list goes to, or why nothing can be dropped there.
pub(crate) fn place_of(listing: &Listing, overlay: &str) -> Result<Place, &'static str> {
    let stripped = strip_overlay(&listing.vpath, overlay);
    let in_overlay = stripped.is_some();
    let rel = stripped.unwrap_or_else(|| listing.vpath.clone());
    match &listing.location {
        Location::Disk(_) if browser::is_texture_pool(&listing.vpath) => Err("Texture pools cannot be changed."),
        Location::Disk(_) => Ok(Place::Folder { rel, in_overlay: in_overlay || listing.origin == Origin::Mods }),
        Location::Archive(..) | Location::Gta4(..) => {
            Ok(Place::Archive { vpath: rel, in_overlay: in_overlay || listing.origin != Origin::Base })
        }
        // RDR2: a game archive with files in lml/replace is still the game's own.
        Location::Rpf8(..) => Ok(Place::Archive { vpath: rel, in_overlay: listing.origin == Origin::Mods }),
        Location::Rpf9(..) => Err("GTA VI archives are read-only."),
        _ => Err("Drop files on a folder, or on a folder inside an archive."),
    }
}

fn ok(shown: &str, target: Target) -> Choice {
    Choice { shown: shown.to_owned(), target: Ok(target) }
}

fn refused(shown: &str, reason: &str) -> Choice {
    Choice { shown: shown.to_owned(), target: Err(reason.to_owned()) }
}

fn already(game: &GameKind, shown: &str) -> Choice {
    refused(shown, &format!("This place is already in the {} folder.", game.overlay))
}

/// What "Copy here" and "Copy to the mods folder" do for a place; `mods_shown` is the place's
/// counterpart in the overlay folder, as shown.
pub(crate) fn offer(game: &GameKind, place: &Place, mods_shown: &str) -> Offer {
    match place {
        Place::Folder { rel, in_overlay: true } => Offer {
            here: ok(mods_shown, Target::Folder { root: LooseRoot::Overlay, rel: rel.clone() }),
            mods: already(game, mods_shown),
        },
        Place::Folder { rel, in_overlay: false } => folder_offer(game, rel, mods_shown),
        Place::Archive { vpath, in_overlay: true } => {
            let here = Target::Archive { vpath: vpath.clone(), in_game: false };
            Offer { here: ok(mods_shown, here), mods: already(game, mods_shown) }
        }
        Place::Archive { vpath, in_overlay: false } => archive_offer(game, vpath, mods_shown),
    }
}

fn folder_offer(game: &GameKind, rel: &str, mods_shown: &str) -> Offer {
    let shown = if rel.is_empty() { "the game folder" } else { rel };
    let here = ok(shown, Target::Folder { root: LooseRoot::Game, rel: rel.to_owned() });
    let mods = if game.game == openrage_app::batch::Game::Rdr2 {
        refused(mods_shown, RDR2_LOOSE)
    } else {
        ok(mods_shown, Target::Folder { root: LooseRoot::Overlay, rel: rel.to_owned() })
    };
    Offer { here, mods }
}

fn archive_offer(game: &GameKind, vpath: &str, mods_shown: &str) -> Offer {
    let here = Target::Archive { vpath: vpath.to_owned(), in_game: true };
    if game.writes_in_game {
        let reason = format!(
            "Changes go into the game files now; lock editing and unlock it again to write into the {} folder.",
            game.overlay
        );
        return Offer { here: ok(vpath, here), mods: refused(mods_shown, &reason) };
    }
    Offer { here: ok(vpath, here), mods: ok(mods_shown, Target::Archive { vpath: vpath.to_owned(), in_game: false }) }
}

/// The counterpart of a place in the overlay folder, relative to the game folder (`mods/x64/data`,
/// RDR2: `lml/replace/update_4/x64/data`).
pub(crate) fn mods_shown(game_dir: &Path, place: &Place, overlay: &str) -> String {
    let path = match place {
        // lml/replace mirrors the insides of archives: folders are only shown by name.
        Place::Folder { rel, .. } if openrage_app::batch::game_of(game_dir) == openrage_app::batch::Game::Rdr2 => {
            return browser::join(overlay, rel);
        }
        Place::Folder { rel, .. } => rage_mods::overlay::overlay_path(game_dir, rel),
        Place::Archive { vpath, .. } => rage_mods::overlay::overlay_path(game_dir, vpath),
    };
    path.and_then(|p| p.strip_prefix(game_dir).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
        .map(|p| p.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| overlay.to_owned())
}

/// The dropped paths as files to copy: folders with everything in them.
pub(crate) fn collect(paths: &[PathBuf]) -> Dropped {
    let mut out = Dropped::default();
    for path in paths {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_dir() {
            out.folders += 1;
            walk(path, &name, &mut out.files);
        } else if path.is_file() {
            out.files.push(LooseFile { rel: name.clone(), source: path.clone() });
        } else {
            out.skipped.push(name);
            continue;
        }
        out.top.push(name);
    }
    out
}

/// Adds the files below `dir` (as `prefix/…`), not following links to folders.
fn walk(dir: &Path, prefix: &str, files: &mut Vec<LooseFile>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let rel = format!("{prefix}/{}", e.file_name().to_string_lossy());
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk(&path, &rel, files);
        } else if path.is_file() {
            files.push(LooseFile { rel, source: path });
        }
    }
}

/// How many of `files` exist already below `dir`, and those of them that are archives.
pub(crate) fn existing_in_folder(dir: &Path, files: &[LooseFile]) -> (usize, Vec<String>) {
    let mut archives = Vec::new();
    let mut n = 0;
    for f in files {
        if vfs::find_case_insensitive(dir, &f.rel).is_some_and(|p| p.is_file()) {
            n += 1;
            if is_archive_name(&f.rel) {
                archives.push(f.rel.clone());
            }
        }
    }
    (n, archives)
}

/// How many of the dropped top-level files the archive folder shown has already (files in dropped folders are
/// not counted).
pub(crate) fn existing_in_listing(items: &[Item], files: &[LooseFile]) -> usize {
    let listed = |name: &str| {
        items
            .iter()
            .any(|i| i.kind != ItemKind::Dir && i.mark != Some(Mark::Removed) && i.name.eq_ignore_ascii_case(name))
    };
    files.iter().filter(|f| !f.rel.contains('/') && listed(&f.rel)).count()
}

/// The folder on disk a folder target names (it need not exist).
fn folder_path(game_dir: &Path, root: LooseRoot, rel: &str) -> PathBuf {
    let base = match root {
        LooseRoot::Game => game_dir.to_path_buf(),
        LooseRoot::Overlay => {
            rage_mods::mods_dir(game_dir).unwrap_or_else(|| game_dir.join(rage_mods::overlay::folder_name(game_dir)))
        }
    };
    if rel.is_empty() { base } else { vfs::find_case_insensitive(&base, rel).unwrap_or_else(|| base.join(rel)) }
}

/// What the dialog says under a choice: why it is not offered, or how many files it replaces. A choice that
/// would replace one of the game's archives is refused.
pub(crate) fn note(game_dir: &Path, choice: &mut Choice, files: &[LooseFile], items: &[Item]) -> String {
    let replaced = match &choice.target {
        Err(reason) => return reason.clone(),
        Ok(Target::Archive { .. }) => existing_in_listing(items, files),
        Ok(Target::Folder { root, rel }) => {
            let (n, archives) = existing_in_folder(&folder_path(game_dir, *root, rel), files);
            if *root == LooseRoot::Game
                && let Some(first) = archives.first()
            {
                let reason = format!("It would replace the game archive {first}; game archives are never replaced.");
                choice.target = Err(reason.clone());
                return reason;
            }
            n
        }
    };
    match replaced {
        0 => String::new(),
        1 => "1 existing file is replaced.".to_owned(),
        n => format!("{n} existing files are replaced."),
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// The drop in a few words: `a.txt`, `3 files`, `2 files and 1 folder (14 files)`.
pub(crate) fn what(d: &Dropped) -> String {
    let loose = d.top.len() - d.folders;
    match (loose, d.folders) {
        (1, 0) => d.top[0].clone(),
        (n, 0) => count(n, "file", "files"),
        (0, f) => format!("{} ({})", count(f, "folder", "folders"), count(d.files.len(), "file", "files")),
        (n, f) => format!(
            "{} and {} ({})",
            count(n, "file", "files"),
            count(f, "folder", "folders"),
            count(d.files.len(), "file", "files")
        ),
    }
}

/// The first dropped names, for the dialog.
pub(crate) fn names(d: &Dropped) -> String {
    let mut text = d.top.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    if d.top.len() > 4 {
        text.push_str(&format!(" and {} more", d.top.len() - 4));
    }
    if !d.skipped.is_empty() {
        text.push_str(&format!(" — left out (not a file or folder): {}", d.skipped.join(", ")));
    }
    text
}

pub(crate) fn game_kind(game_dir: &Path) -> GameKind {
    GameKind { overlay: overlay_name(), game: openrage_app::batch::game_of(game_dir), writes_in_game: writes_in_game() }
}

/// One package on its own is meant to be installed, as when the program opens it. False when it is something else.
fn package_dropped(ui: &AppWindow, paths: &[PathBuf]) -> bool {
    let [path] = paths else { return false };
    let Some(extension) = path.extension().filter(|_| path.is_file()) else { return false };
    if extension.eq_ignore_ascii_case("oiv") {
        open_package(ui, path.clone());
    } else if extension.eq_ignore_ascii_case("orp") {
        offer_plugin_package(ui, path.clone());
    } else {
        return false;
    }
    true
}

/// Files dropped on the file list (from the `DropArea` or from another application): asks where to copy them.
pub(crate) fn files_dropped(ui: &AppWindow, paths: Vec<PathBuf>) {
    let Some(game_dir) = game_dir() else { return ui.set_status("Open a game first.".into()) };
    if package_dropped(ui, &paths) {
        return;
    }
    let dropped = collect(&paths);
    // Before the place: an opened audio container takes sounds, though it is no folder.
    if audio_replace_ui::dropped(ui, &dropped.files) {
        return;
    }
    let overlay = overlay_name();
    let place = with_app(|a| a.listing.as_ref().map(|l| place_of(l, overlay)));
    let place = match place {
        Some(Ok(p)) => p,
        Some(Err(reason)) => return ui.set_status(reason.into()),
        None => return,
    };
    if dropped.files.is_empty() {
        return ui.set_status("Nothing to copy: only files and folders (with files in them) can be dropped.".into());
    }
    let game = game_kind(&game_dir);
    let mut offer = offer(&game, &place, &mods_shown(&game_dir, &place, game.overlay));
    let items = with_app(|a| a.listing.as_ref().map(|l| l.items.clone())).unwrap_or_default();
    let here_note = note(&game_dir, &mut offer.here, &dropped.files, &items);
    let here_note = warned(&offer.here, here_note, with_app(|a| a.cfg.keep_originals.unwrap_or(true)));
    let mods_note = note(&game_dir, &mut offer.mods, &dropped.files, &items);
    ui.set_drop_title(format!("Copy {}", what(&dropped)).into());
    ui.set_drop_names(names(&dropped).into());
    ui.set_drop_here_path(offer.here.shown.clone().into());
    ui.set_drop_here_note(here_note.into());
    ui.set_drop_here_ok(offer.here.target.is_ok());
    ui.set_drop_mods_path(offer.mods.shown.clone().into());
    ui.set_drop_mods_note(mods_note.into());
    ui.set_drop_mods_ok(offer.mods.target.is_ok());
    let select = (dropped.top.len() == 1 && dropped.folders == 0).then(|| dropped.top[0].clone());
    let pending = Pending { what: what(&dropped), files: dropped.files, offer, select, replace: None };
    with_app(|a| a.pending_drop = Some(pending));
    ui.set_drop_visible(true);
}

/// The dialog's answer: copy into the place shown (`to_mods` false) or to the overlay folder.
pub(crate) fn drop_copy(ui: &AppWindow, to_mods: bool) {
    ui.set_drop_visible(false);
    let Some(pending) = with_app(|a| a.pending_drop.take()) else { return };
    let choice = if to_mods { pending.offer.mods } else { pending.offer.here };
    let target = match choice.target {
        Ok(t) => t,
        Err(reason) => return ui.set_status(reason.into()),
    };
    if !ui.get_edit_mode() || with_app(|a| a.busy) {
        return ui.set_status("Copying needs edit mode: unlock editing, then drop the files again.".into());
    }
    if let Some((name, data)) = pending.replace {
        return replace_entry(ui, target, (name, data), pending.what, pending.select);
    }
    let description = format!("Copied {} to {}", pending.what, choice.shown);
    match target {
        Target::Archive { vpath, in_game } => {
            let job = ArchiveJob { vpath, in_game, files: pending.files, description };
            copy_into_archive(ui, job, pending.select)
        }
        Target::Folder { root, rel } => {
            let job = FolderJob { root, rel, files: pending.files, description };
            copy_into_folder(ui, job, pending.select)
        }
    }
}

/// Writes new content over an entry (name, content) of the archive folder (Replace… or a drop that converts
/// files), then selects the row `select`.
fn replace_entry(
    ui: &AppWindow,
    target: Target,
    (name, data): (String, Vec<u8>),
    what: String,
    select: Option<String>,
) {
    let Target::Archive { vpath, in_game } = target else {
        return ui.set_status("Only entries of archives can be replaced this way.".into());
    };
    let keep_original = with_app(|a| a.cfg.keep_originals.unwrap_or(true));
    let dest = if in_game { Dest::Game { keep_original } } else { Dest::Overlay };
    let ops = vec![(browser::join(&vpath, &name), OpTarget::Op(Op::Set(data)))];
    run_archive_ops_to(ui, ops, format!("Replaced {what}"), select, Some(dest));
}

/// Files to write into an archive folder.
struct ArchiveJob {
    vpath: String,
    in_game: bool,
    files: Vec<LooseFile>,
    description: String,
}

/// Writes the files into the archive like an import (they are read in the background).
fn copy_into_archive(ui: &AppWindow, job: ArchiveJob, select: Option<String>) {
    let ops = job.files.into_iter().map(|f| (browser::join(&job.vpath, &f.rel), OpTarget::Read(f.source))).collect();
    let keep_original = with_app(|a| a.cfg.keep_originals.unwrap_or(true));
    let dest = if job.in_game { Dest::Game { keep_original } } else { Dest::Overlay };
    run_archive_ops_to(ui, ops, job.description, select, Some(dest));
}

/// What the dialog says about changing a game archive in place.
pub(crate) fn in_game_warning(keeps_original: bool) -> &'static str {
    if keeps_original {
        "Changes the game's own archive. The original is copied once first, which can take a while and as much \
         space as the archive."
    } else {
        "Changes the game's own archive. No copy of the original is kept (see Settings); only Undo brings it back."
    }
}

/// `note` with the warning in front, when the choice changes a game archive in place.
pub(crate) fn warned(choice: &Choice, note: String, keeps_original: bool) -> String {
    match &choice.target {
        Ok(Target::Archive { in_game: true, .. }) if note.is_empty() => in_game_warning(keeps_original).to_owned(),
        Ok(Target::Archive { in_game: true, .. }) => format!("{} {note}", in_game_warning(keeps_original)),
        _ => note,
    }
}

/// Loose files to copy into a folder.
pub(crate) struct FolderJob {
    pub(crate) root: LooseRoot,
    pub(crate) rel: String,
    pub(crate) files: Vec<LooseFile>,
    pub(crate) description: String,
}

impl FolderJob {
    /// Copies the files (on the calling thread).
    pub(crate) fn run(&self, game_dir: &Path) -> anyhow::Result<usize> {
        install::copy_loose(game_dir, self.root, &self.rel, &self.files, &self.description)
    }
}

/// Copies loose files in the background, then shows the folder again.
fn copy_into_folder(ui: &AppWindow, job: FolderJob, select: Option<String>) {
    let Some((game_dir, current)) =
        with_app(|a| Some((a.game_dir.clone()?, a.listing.as_ref().map(|l| l.vpath.clone()).unwrap_or_default())))
    else {
        return;
    };
    set_busy(ui, true, format!("{}…", job.description.replacen("Copied", "Copying", 1)));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let started = Instant::now();
        let result = job.run(&game_dir);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false, String::new());
            match result {
                Ok(_) => {
                    show_copied(&ui, job.root == LooseRoot::Overlay, &current, select.as_deref());
                    ui.set_status(format!("{} — {:.2}s", job.description, started.elapsed().as_secs_f32()).into());
                }
                Err(e) => show_error(&ui, format!("Copying failed: {e:#}")),
            }
        });
    });
}

/// After copying: the folder again (with the mods overlay on, when the files went there), the copy selected.
pub(crate) fn show_copied(ui: &AppWindow, into_overlay: bool, current: &str, select: Option<&str>) {
    if into_overlay {
        with_app(|a| a.overlay = true);
        ui.set_mods_available(true);
        ui.set_mods_overlay(true);
    }
    rebuild_tree(ui);
    navigate_now(ui, current, false);
    if select.is_some() {
        refresh_files(ui, select);
    }
    refresh_undo(ui);
}

/// The files of one drop from another application, which winit reports one event at a time.
#[derive(Default)]
pub(crate) struct DropBatch(Vec<PathBuf>);

impl DropBatch {
    /// Adds a dropped file; true for the first file of a new drop.
    pub(crate) fn push(&mut self, path: PathBuf) -> bool {
        self.0.push(path);
        self.0.len() == 1
    }

    /// The files dropped so far; the next file starts a new drop.
    pub(crate) fn take(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.0)
    }
}

/// How long to wait for the rest of a drop's files after the first (winit sends them all at once).
const BATCH_WAIT: Duration = Duration::from_millis(60);

/// Files dragged from other applications reach the window as winit events (X11, Windows, macOS; Wayland is not
/// supported by winit 0.30; `backend` opens the window on X11 instead when the setting asks for it), one per file
/// (see [`crate::os_events`]). They are collected and handled like a drop on the list.
pub(crate) struct OsDrops {
    batch: Rc<RefCell<DropBatch>>,
    weak: Weak<AppWindow>,
}

impl OsDrops {
    pub(crate) fn new(ui: &AppWindow) -> Self {
        Self { batch: Rc::default(), weak: ui.as_weak() }
    }

    /// Takes in a dropped file; the first of a drop waits briefly for the others.
    pub(crate) fn push(&self, path: PathBuf) {
        if self.batch.borrow_mut().push(path) {
            let (batch, weak) = (Rc::clone(&self.batch), self.weak.clone());
            slint::Timer::single_shot(BATCH_WAIT, move || {
                let paths = batch.borrow_mut().take();
                with_ui(&weak, |ui| files_dropped(ui, paths));
            });
        }
    }
}

#[cfg(test)]
mod tests;
