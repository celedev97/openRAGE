//! File → New DLC pack…: a wizard that creates a GTA V DLC pack step by step
//! (name, kind, content, options, package details, summary). The steps and what each allows
//! live in [`Wizard`] (plain Rust, tested without a window); the window in
//! `dlc_pack.slint` only shows its [`view`]. Planning the content and creating
//! the pack run in the background.

mod wizard;

use std::cell::RefCell;

use openrage_app::dlc_pack::{self, CreatedPack, DEFAULT_ORDER, DLCPACKS, Destination, Kind, Spec};

pub(crate) use self::wizard::*;
use crate::*;

thread_local! {
    /// The open wizard.
    static WIZARD: RefCell<Option<Wizard>> = const { RefCell::new(None) };
    /// The wizard's window, kept for the next time once it was opened.
    static WINDOW: RefCell<Option<DlcPackWindow>> = const { RefCell::new(None) };
}

/// Runs `f` on the open wizard; `None` when there is none.
fn with_wizard<R>(f: impl FnOnce(&mut Wizard) -> R) -> Option<R> {
    WIZARD.with(|w| w.borrow_mut().as_mut().map(f))
}

/// The wizard's window, if it was opened.
pub(crate) fn window() -> Option<DlcPackWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(ComponentHandle::clone_strong))
}

/// Whether the wizard is open (and its window shown).
pub(crate) fn is_open() -> bool {
    with_wizard(|_| ()).is_some() && window().is_some_and(|w| w.window().is_visible())
}

/// Shows the wizard's state in its window.
fn refresh() {
    if let (Some(v), Some(win)) = (with_wizard(|w| view(w)), window()) {
        win.set_view(v);
    }
}

/// File → New DLC pack…: opens the wizard at its first step in its window,
/// or brings an open wizard to the front.
pub(crate) fn open(ui: &AppWindow) {
    if is_open() {
        if let Some(win) = window() {
            let _ = win.show();
        }
        return;
    }
    if with_app(|a| a.busy) {
        return;
    }
    let win = match window() {
        Some(w) => w,
        None => {
            let Ok(win) = DlcPackWindow::new() else { return };
            wire(&win, ui);
            WINDOW.with(|w| *w.borrow_mut() = Some(win.clone_strong()));
            win
        }
    };
    WIZARD.with(|w| *w.borrow_mut() = Some(Wizard::new(game_dir())));
    win.set_name(SharedString::new());
    win.set_order(DEFAULT_ORDER as i32);
    win.set_theme_mode(ui.get_theme_mode());
    win.set_edit_mode(ui.get_edit_mode());
    win.set_overlay_folder(ui.get_overlay_folder());
    win.set_mono_font(ui.get_mono_font());
    crate::accent::apply(&win);
    refresh();
    let _ = win.show();
}

fn wire(win: &DlcPackWindow, ui: &AppWindow) {
    let main = ui.as_weak();
    win.on_action(move |what, value| with_ui(&main, |ui| action(ui, &what, value)));
    win.on_name_edited(move |text| name_edited(&text));
    let main = ui.as_weak();
    win.on_set_edit_mode(move |on| with_ui(&main, |ui| ui.set_edit_mode(on)));
    win.on_details_edited(move |field, text| details_edited(&field, &text));
    // Closing the window cancels, unless the pack is being created.
    win.window().on_close_requested(|| {
        if with_wizard(|w| w.running) == Some(true) {
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        WIZARD.with(|w| *w.borrow_mut() = None);
        slint::CloseRequestResponse::HideWindow
    });
}

fn close() {
    WIZARD.with(|w| *w.borrow_mut() = None);
    if let Some(win) = window() {
        let _ = win.hide();
    }
}

/// The window follows the main window's edit mode.
pub(crate) fn set_edit_mode(on: bool) {
    if let Some(win) = window() {
        win.set_edit_mode(on);
    }
}

/// The window follows the main window's theme and accent.
pub(crate) fn set_theme(mode: i32) {
    if let Some(win) = window() {
        win.set_theme_mode(mode);
    }
}

pub(crate) fn set_accent() {
    if let Some(win) = window() {
        crate::accent::apply(&win);
    }
}

/// The name field changed.
pub(crate) fn name_edited(text: &str) {
    with_wizard(|w| w.set_name(text));
    refresh();
}

/// What a button or choice of the wizard does: its name and its handler,
/// which gets the main window and the value (see `DlcPackWindow` in `dlc_pack.slint`).
type Handler = fn(&AppWindow, i32);
const ACTIONS: [(&str, Handler); 11] = [
    ("kind", set_kind),
    ("source", |ui, _| pick_source(ui)),
    ("place", choose_place),
    ("folder", |ui, _| pick_destination(ui)),
    ("icon", |ui, _| pick_icon(ui)),
    ("icon-remove", |_, _| {
        with_wizard(|w| w.details.remove_icon());
    }),
    ("list", |_, value| {
        with_wizard(|w| w.add_to_list = value != 0);
    }),
    ("order", |_, value| {
        with_wizard(|w| w.order = value.max(1) as u32);
    }),
    ("back", |_, _| {
        with_wizard(Wizard::back);
    }),
    ("next", next),
    ("create", |ui, _| create(ui)),
];

/// A button or choice of the wizard (see `DlcPackWindow` in `dlc_pack.slint`); `ui` is the main window.
pub(crate) fn action(ui: &AppWindow, what: &str, value: i32) {
    if what == "cancel" {
        cancel();
        return;
    }
    match ACTIONS.iter().find(|(name, _)| *name == what) {
        Some((_, handler)) => handler(ui, value),
        None => log::warn!("unknown DLC pack wizard action {what}"),
    }
    refresh();
}

/// Closes the wizard, unless the pack is being created.
fn cancel() {
    if with_wizard(|w| w.running) != Some(true) {
        close();
    }
}

fn set_kind(_: &AppWindow, value: i32) {
    if let Some(kind) = usize::try_from(value).ok().and_then(|i| Kind::ALL.get(i)) {
        with_wizard(|w| w.set_kind(*kind));
    }
}

/// A place card: 0 the game, 1 a folder, else a package.
fn choose_place(_: &AppWindow, value: i32) {
    with_wizard(|w| match value {
        0 => w.choose_game(),
        1 => w.choose_folder_place(),
        _ => w.choose_package(),
    });
}

fn pick_icon(ui: &AppWindow) {
    oiv_create_ui::pick_icon(ui, |_, name, data| {
        with_wizard(|w| w.details.set_icon(name, data));
        refresh();
    })
}

fn next(ui: &AppWindow, _: i32) {
    if with_wizard(Wizard::next) == Some(true) {
        start_plan(ui);
    }
}

/// Plans the content folder in the background (it may hold many files).
fn start_plan(ui: &AppWindow) {
    let Some((id, spec)) = with_wizard(Wizard::start_plan).flatten() else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = dlc_pack::plan(&spec).map_err(|e| format!("{e:#}"));
        let _ = weak.upgrade_in_event_loop(move |_| {
            with_wizard(|w| w.plan_done(id, result));
            refresh();
        });
    });
}

/// A field of the package details changed.
pub(crate) fn details_edited(field: &str, value: &str) {
    with_wizard(|w| w.edit_details(field, value));
    refresh();
}

/// A folder dialog in the background; `apply` gets the chosen folder on the UI thread.
pub(crate) fn pick_folder(ui: &AppWindow, title: &'static str, start: Option<PathBuf>, apply: fn(&AppWindow, PathBuf)) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = &start {
            dialog = dialog.set_directory(dir);
        }
        if let Some(dir) = dialog.pick_folder() {
            let _ = weak.upgrade_in_event_loop(move |ui| apply(&ui, dir));
        }
    });
}

fn pick_source(ui: &AppWindow) {
    let start = with_wizard(|w| w.source.clone()).flatten().or_else(game_dir);
    pick_folder(ui, "Folder with the pack's files", start, |ui, dir| {
        with_wizard(|w| w.set_source(dir));
        start_plan(ui);
        refresh();
    });
}

fn pick_destination(ui: &AppWindow) {
    let start = with_wizard(|w| w.folder.clone()).flatten();
    pick_folder(ui, "Folder to save the DLC pack in", start, |_, dir| {
        with_wizard(|w| w.choose_folder(dir));
        refresh();
    });
}

/// Creates the pack: a package after asking where to save it, else at once.
fn create(ui: &AppWindow) {
    let ready = with_wizard(|w| (w.step == Step::Summary && w.can_next()).then(|| (w.package(), w.name.clone())));
    match ready.flatten() {
        Some((true, name)) => {
            oiv_create_ui::pick_package_path(ui, oiv_create_ui::package_file_name(&name), |ui, path| {
                if let Some(dest) = with_wizard(|w| w.package_destination(path)) {
                    start_create(ui, dest);
                }
            })
        }
        Some((false, _)) => {
            if let Some(dest) = with_wizard(|w| w.destination()).flatten() {
                start_create(ui, dest);
            }
        }
        None => {}
    }
}

/// Creates the pack at `dest` in the background.
fn start_create(ui: &AppWindow, dest: Destination) {
    let ready = with_wizard(|w| {
        if w.step != Step::Summary || !w.can_next() {
            return None;
        }
        w.running = true;
        w.error.clear();
        Some(w.spec())
    });
    let Some(spec) = ready.flatten() else { return };
    refresh();
    let (game, keys) = with_app(|a| (a.game_dir.clone(), a.keys.clone()));
    set_busy(ui, true, format!("Creating DLC pack {}…", spec.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = dlc_pack::create(game.as_deref(), keys, &spec, &dest);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false, String::new());
            finish(&ui, &spec, &dest, result);
        });
    });
}

/// After creating: closes the wizard and shows a pack in the game in the list,
/// or shows the error in the wizard.
pub(crate) fn finish(ui: &AppWindow, spec: &Spec, dest: &Destination, result: anyhow::Result<CreatedPack>) {
    match result {
        Ok(created) => {
            close();
            match dest {
                Destination::Game => new_archive_ui::show_in_list(ui, &format!("{DLCPACKS}/{}/dlc.rpf", spec.name)),
                Destination::Package { info, .. } => oiv_create_ui::remember_author(&info.author),
                Destination::Folder(_) => {}
            }
            ui.set_status(created_message(&spec.name, &created, dest, spec.add_to_list).into());
        }
        Err(e) => {
            log::error!("Creating DLC pack {} failed: {e:#}", spec.name);
            with_wizard(|w| {
                w.running = false;
                w.error = format!("Creating the pack failed: {e:#}");
            });
            refresh();
        }
    }
}

#[cfg(test)]
mod tests;
