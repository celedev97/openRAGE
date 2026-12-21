//! "Duplicate to mods folder": copies a game file to the same path in the
//! overlay folder, so later changes go into the copy. A loose file or a
//! top-level archive is copied as it is; for anything inside an archive the
//! counterpart is the copy of its top-level archive.

use crate::drop_ui::strip_overlay;
use crate::*;

/// What "Duplicate" copies for a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Duplicate {
    /// This loose file or top-level archive (path relative to the game folder).
    Whole(String),
    /// The top-level archive `archive`, which holds `inside` (the row's name).
    Holder { archive: String, inside: String },
}

impl Duplicate {
    /// The game file that is copied.
    pub(crate) fn copied(&self) -> &str {
        match self {
            Self::Whole(rel) => rel,
            Self::Holder { archive, .. } => archive,
        }
    }

    /// The status text after copying (`created`: false when the overlay folder had the copy already).
    pub(crate) fn message(&self, created: bool, folder: &str) -> String {
        match (self, created) {
            (_, false) => format!("{} is already in the {folder} folder.", self.copied()),
            (Self::Whole(rel), true) => format!("Copied {rel} to the {folder} folder; the game now loads the copy."),
            (Self::Holder { archive, inside }, true) => format!(
                "Copied {archive}, the archive that holds {inside}, to the {folder} folder; changes inside it now go into \
                 the copy."
            ),
        }
    }
}

/// What the duplicate entry needs to know about the open game.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DupGame {
    pub(crate) overlay: &'static str,
    /// A game is open whose overlay folder takes whole files (not RDR2's lml/replace, not GTA VI).
    pub(crate) supported: bool,
}

/// The open game, for the duplicate entry.
pub(crate) fn dup_game() -> DupGame {
    let supported =
        game_dir().is_some_and(|d| !matches!(detect::game_of(&d, &["rdr2", "gta6"]), Some(Game::Rdr2 | Game::Gta6)));
    DupGame { overlay: overlay_name(), supported }
}

/// Whether a row offers "Duplicate to mods folder": files and archives of the game on disk, and anything inside
/// one of the game's archives — not what comes from the overlay folder already, search hits, changes or history.
pub(crate) fn offered(game: DupGame, listing: &Listing, item: &Item) -> bool {
    if !game.supported || item.vpath.is_some() || item.mark.is_some() {
        return false;
    }
    if listing.origin == Origin::Mods || strip_overlay(&listing.vpath, game.overlay).is_some() {
        return false;
    }
    match listing.location {
        Location::Disk(_) => {
            matches!(item.kind, ItemKind::File | ItemKind::Resource | ItemKind::Archive)
                && !browser::is_texture_pool(&listing.vpath)
        }
        Location::Archive(..) | Location::Gta4(..) => true,
        _ => false,
    }
}

/// What duplicating the item at `vpath` copies: on disk the file itself, inside an archive its top-level archive.
pub(crate) fn plan(game_dir: &Path, vpath: &str, on_disk: bool) -> Option<Duplicate> {
    if on_disk {
        return Some(Duplicate::Whole(vpath.to_owned()));
    }
    let t = install::split(game_dir, vpath)?;
    let inside = vpath.rsplit('/').next().unwrap_or(vpath).to_owned();
    Some(if t.inner.is_empty() {
        Duplicate::Whole(t.archive)
    } else {
        Duplicate::Holder { archive: t.archive, inside }
    })
}

/// "Duplicate to mods folder" on a row of the file list.
pub(crate) fn duplicate_row(ui: &AppWindow, row: usize) {
    let game = dup_game();
    let found = with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = listing.items.get(*a.visible.get(row)?)?;
        let on_disk = matches!(listing.location, Location::Disk(_));
        offered(game, listing, item).then(|| (browser::join(&listing.vpath, &item.name), on_disk, item.name.clone()))
    });
    let Some((vpath, on_disk, name)) = found else { return };
    run_duplicate(ui, &vpath, on_disk, Some(name));
}

/// "Duplicate to mods folder" on an archive in the folder tree.
pub(crate) fn duplicate_tree_node(ui: &AppWindow, vpath: &str) {
    if dup_game().supported {
        run_duplicate(ui, vpath, false, None);
    }
}

fn run_duplicate(ui: &AppWindow, vpath: &str, on_disk: bool, select: Option<String>) {
    let Some(game_dir) = game_dir() else { return };
    if !ui.get_edit_mode() || with_app(|a| a.busy) {
        return ui.set_status("Duplicating needs edit mode: unlock editing first.".into());
    }
    let Some(plan) = plan(&game_dir, vpath, on_disk) else {
        return ui.set_status(format!("{vpath} has no counterpart in the {} folder.", overlay_name()).into());
    };
    let current = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())).unwrap_or_default();
    let folder = overlay_name();
    set_busy(ui, true, format!("Copying {} into the {folder} folder…", plan.copied()));
    copy_notice::show(ui, install::first_copy(&game_dir, plan.copied(), install::Dest::Overlay).into_iter().collect());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = install::duplicate_to_overlay(&game_dir, plan.copied());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false, String::new());
            match result {
                Ok((_, created)) => {
                    drop_ui::show_copied(&ui, true, &current, select.as_deref());
                    ui.set_status(plan.message(created, folder).into());
                }
                Err(e) => show_error(&ui, format!("Duplicating failed: {e:#}")),
            }
        });
    });
}

#[cfg(test)]
mod tests;
