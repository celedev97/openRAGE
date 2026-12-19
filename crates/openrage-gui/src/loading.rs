//! What the window waits for while it loads in the background: a folder or
//! archive being opened, a file that opens in a window of its own, and other
//! slow work such as exporting or searching. The status bar shows a spinner;
//! what is being opened also has one in its row, in place of its icon, or over
//! the file list if no row stands for it. The spinners wait a moment before they show, so quick
//! work does not make them flash.
//!
//! [`begin`] hands out a [`Loading`] that is moved into the worker thread;
//! when it is dropped (done, failed, dropped as stale, even a panic) the
//! spinner goes away again.

use crate::AppWindow;
use crate::browser::{self, Item, Listing};
use slint::{ComponentHandle, Model};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

/// Load ids, unique across threads (a worker may start a load, see [`begin_in`]).
static NEXT: AtomicU64 = AtomicU64::new(1);

/// What a load is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A folder or archive opened in the file list (its path, "" for the game folder).
    Place(String),
    /// A file that opens in a window of its own, or a folder unfolded in the tree (its path).
    File(String),
    /// Anything else the window waits for.
    Work,
}

/// The loads still running (UI thread only).
#[derive(Default)]
pub(crate) struct Loads {
    active: Vec<(u64, Kind)>,
    /// The last place asked for: only it is shown as opening, an older one
    /// still running is about to be dropped.
    last_place: Option<u64>,
}

impl Loads {
    pub(crate) fn begin(&mut self, kind: Kind) -> u64 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.start(id, kind);
        id
    }

    fn start(&mut self, id: u64, kind: Kind) {
        if matches!(kind, Kind::Place(_)) {
            self.last_place = Some(id);
        }
        self.active.push((id, kind));
    }

    /// Ends a load; false when it had ended already.
    pub(crate) fn end(&mut self, id: u64) -> bool {
        let before = self.active.len();
        self.active.retain(|(i, _)| *i != id);
        self.active.len() != before
    }

    /// Whether other work than opening a place is running.
    pub(crate) fn working(&self) -> bool {
        self.active.iter().any(|(_, k)| !matches!(k, Kind::Place(_)))
    }

    /// The files being opened, the one asked for last first.
    pub(crate) fn files(&self) -> impl Iterator<Item = &str> {
        self.active.iter().rev().filter_map(|(_, k)| match k {
            Kind::File(path) => Some(path.as_str()),
            _ => None,
        })
    }

    /// The place being opened, if the last one asked for is still loading.
    pub(crate) fn opening(&self) -> Option<&str> {
        let last = self.last_place?;
        self.active.iter().find(|(i, _)| *i == last).and_then(|(_, k)| match k {
            Kind::Place(p) => Some(p.as_str()),
            _ => None,
        })
    }
}

thread_local! {
    static LOADS: RefCell<Loads> = RefCell::new(Loads::default());
}

/// A running load; dropping it (on any thread) ends it.
#[must_use = "the load ends when this is dropped"]
pub(crate) struct Loading {
    id: u64,
    ui: slint::Weak<AppWindow>,
}

impl Drop for Loading {
    fn drop(&mut self) {
        let id = self.id;
        let _ = self.ui.upgrade_in_event_loop(move |ui| finish(&ui, id));
    }
}

/// Starts a load (on the UI thread); keep the returned [`Loading`] until it is done.
pub(crate) fn begin(ui: &AppWindow, kind: Kind) -> Loading {
    let id = LOADS.with(|l| l.borrow_mut().begin(kind));
    show(ui);
    Loading { id, ui: ui.as_weak() }
}

/// Starts opening the file at `vpath` in a window of its own: [`begin`] with [`Kind::File`].
pub(crate) fn file(ui: &AppWindow, vpath: &str) -> Loading {
    begin(ui, Kind::File(vpath.to_owned()))
}

/// Starts other work the window waits for: [`begin`] with [`Kind::Work`].
pub(crate) fn work(ui: &AppWindow) -> Loading {
    begin(ui, Kind::Work)
}

/// [`begin`] from any thread, e.g. once a worker knows it has work to do (after a file dialog). The load starts
/// when the UI thread gets to it; ending it is queued after that, so it never ends before it began.
pub(crate) fn begin_in(ui: &slint::Weak<AppWindow>, kind: Kind) -> Loading {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let _ = ui.upgrade_in_event_loop(move |ui| {
        LOADS.with(|l| l.borrow_mut().start(id, kind));
        show(&ui);
    });
    Loading { id, ui: ui.clone() }
}

fn finish(ui: &AppWindow, id: u64) {
    if LOADS.with(|l| l.borrow_mut().end(id)) {
        show(ui);
    }
}

/// Whether `path` is the folder or archive being opened in the file list.
pub(crate) fn is_opening_place(path: &str) -> bool {
    LOADS.with(|l| l.borrow().opening() == Some(path))
}

/// The paths of everything being opened: its rows show a spinner.
pub(crate) struct Opening(Vec<String>);

impl Opening {
    /// What is being opened now.
    pub(crate) fn now() -> Self {
        LOADS.with(|l| {
            let l = l.borrow();
            Self(l.files().chain(l.opening()).filter(|p| !p.is_empty()).map(str::to_owned).collect())
        })
    }

    pub(crate) fn has(&self, path: &str) -> bool {
        self.0.iter().any(|p| p.eq_ignore_ascii_case(path))
    }

    /// Whether the row of `item` in `listing` stands for something being opened.
    pub(crate) fn has_item(&self, listing: &Listing, item: &Item) -> bool {
        !self.0.is_empty() && self.has(&item_path(listing, item))
    }
}

fn item_path(listing: &Listing, item: &Item) -> String {
    item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name))
}

fn show(ui: &AppWindow) {
    let shown = show_in_rows(ui);
    LOADS.with(|l| {
        let l = l.borrow();
        let file = l.files().find(|p| !shown.has(p)).unwrap_or_default();
        let place = l.opening().filter(|p| !shown.has(p));
        ui.set_loading(l.working());
        ui.set_opening_file(file.rsplit('/').next().unwrap_or(file).into());
        ui.set_opening(place.is_some());
        ui.set_opening_place(place.unwrap_or_default().into());
    });
}

/// Puts the spinner into the rows of the file list and the folder tree that are being opened, and takes it out of
/// the others. Returns what has a row.
fn show_in_rows(ui: &AppWindow) -> Opening {
    let opening = Opening::now();
    // By path, not by row: the list may have been sorted or filtered since.
    let rows: Vec<Option<String>> = crate::APP.with(|a| {
        let a = a.borrow();
        let Some((a, listing)) = a.as_ref().and_then(|a| Some((a, a.listing.as_ref()?))) else { return Vec::new() };
        let path = |&i: &usize| listing.items.get(i).map(|item| item_path(listing, item));
        a.visible.iter().map(|i| path(i).filter(|p| opening.has(p))).collect()
    });
    let files = ui.get_files();
    for (row, path) in rows.iter().enumerate() {
        if let Some(data) = files.row_data(row).filter(|d| d.opening != path.is_some()) {
            files.set_row_data(row, crate::FileRow { opening: path.is_some(), ..data });
        }
    }
    let mut shown: Vec<String> = rows.into_iter().flatten().collect();
    let tree = ui.get_tree();
    for (row, data) in tree.iter().enumerate() {
        let here = opening.has(&data.path);
        if here {
            shown.push(data.path.to_string());
        }
        if data.opening != here {
            tree.set_row_data(row, crate::TreeRow { opening: here, ..data });
        }
    }
    Opening(shown)
}

#[cfg(test)]
mod tests;
