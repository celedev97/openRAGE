//! Installing an OpenIV package (`.oiv`): the window that shows what a package is and does, tells
//! whether it can be installed (and if not, why, in plain words) and reports the result of the
//! installation. What it shows is decided here in plain Rust ([`Offer`], [`State`], [`view`]),
//! tested without a window; `oiv_install.slint` only shows the [`OivInstallView`]. Reading the
//! package and installing it run in the background (`mods_ui.rs`).

use std::cell::RefCell;
use std::collections::HashSet;

use openrage_app::oiv::Metadata;
use openrage_app::oiv::install::Report;

use crate::*;

/// One change of the package, as shown in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    /// 0 add, 1 replace, 2 delete, 3 edit, 4 create, 5 other (see `OivRow`).
    pub kind: i32,
    /// The path inside its archive.
    pub path: String,
    pub detail: String,
}

/// The changes inside one top-level archive (`update/update.rpf`; empty for files outside archives).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub archive: String,
    pub changes: Vec<Change>,
}

/// A blocker or a note, sorted into what it means (see `problem-text` in `oiv_install.slint`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub blocker: bool,
    pub kind: i32,
    pub subject: String,
    pub technical: String,
}

/// What a package says about itself and would do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Offer {
    pub name: String,
    pub version: String,
    pub author: String,
    pub web: String,
    pub description: String,
    pub groups: Vec<Group>,
    pub problems: Vec<Problem>,
}

impl Offer {
    pub fn changes(&self) -> usize {
        self.groups.iter().map(|g| g.changes.len()).sum()
    }

    pub fn blockers(&self) -> usize {
        self.problems.iter().filter(|p| p.blocker).count()
    }

    /// How many changes there are of each kind (see [`Change::kind`]).
    pub fn kinds(&self) -> [i32; 6] {
        let mut counts = [0; 6];
        for c in self.groups.iter().flat_map(|g| &g.changes) {
            counts[c.kind as usize] += 1;
        }
        counts
    }
}

/// Where the installation is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stage {
    Preview,
    Installing,
    Done {
        seconds: String,
    },
    /// The reason, and how many changes were already written (they stay in History).
    Failed {
        error: String,
        kept: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct State {
    pub offer: Offer,
    pub stage: Stage,
    /// The archives (by index) whose changes are listed.
    pub open: HashSet<usize>,
}

impl State {
    pub fn new(offer: Offer) -> Self {
        // A single archive is shown unfolded; with several they start folded, as there can be hundreds of changes.
        let open = if offer.groups.len() == 1 { HashSet::from([0]) } else { HashSet::new() };
        State { offer, stage: Stage::Preview, open }
    }

    pub fn toggle(&mut self, group: usize) {
        if !self.open.remove(&group) {
            self.open.insert(group);
        }
    }
}

/// `x64e.rpf/levels/a.ymap` → (`x64e.rpf`, `levels/a.ymap`), `update/update.rpf/common/x.meta` →
/// (`update/update.rpf`, `common/x.meta`); a path outside archives has no archive.
pub(crate) fn split_target(target: &str) -> (String, String) {
    let target = target.replace('\\', "/");
    let parts: Vec<&str> = target.split('/').filter(|p| !p.is_empty()).collect();
    match parts.iter().position(|p| p.to_ascii_lowercase().ends_with(".rpf")) {
        Some(i) => (parts[..=i].join("/"), parts[i + 1..].join("/")),
        None => (String::new(), parts.join("/")),
    }
}

fn change_kind(action: &str) -> i32 {
    match action {
        "Add" => 0,
        "Replace" => 1,
        "Delete" => 2,
        "Edit" => 3,
        "Create" => 4,
        _ => 5,
    }
}

/// The messages about one subject: how they begin and end around it, and the case `oiv_install.slint` explains.
/// The first that fits counts.
const MESSAGES: [(&str, &str, i32); 8] = [
    ("the package lacks content file ", "", 1),
    ("archive type ", " is not supported for GTA V", 2),
    ("archive ", " does not exist", 3),
    ("text file ", " does not exist", 4),
    ("XML file ", " does not exist", 5),
    ("PSO file ", " does not exist", 7),
    ("", " does not exist; nothing to delete", 11),
    ("", ": game files are never deleted; skipped", 12),
];

/// The case a message belongs to and what it is about; 0 for one without an explanation of its own.
fn case_of(text: &str) -> (i32, &str) {
    if text.contains("selects nothing") {
        return (6, text.split_once(": ").map_or("", |(file, _)| file));
    }
    if let Some(s) = text.strip_prefix("defragmentation of ") {
        return (10, s.split(" skipped").next().unwrap_or(s));
    }
    let about = |&(start, end, kind): &(&str, &str, i32)| Some((kind, text.strip_prefix(start)?.strip_suffix(end)?));
    MESSAGES.iter().find_map(about).unwrap_or((0, ""))
}

/// What the tool said about a package's problem, sorted into the cases `oiv_install.slint` explains.
pub(crate) fn classify(text: &str, blocker: bool) -> Problem {
    let (kind, subject) = case_of(text);
    Problem { blocker, kind, subject: subject.trim_matches('"').to_owned(), technical: text.to_owned() }
}

/// What a package says and what installing it would do.
pub(crate) fn offer(m: &Metadata, report: &Report) -> Offer {
    let mut groups: Vec<Group> = Vec::new();
    for step in &report.steps {
        let (archive, path) = split_target(&step.target);
        let change = Change { kind: change_kind(step.action), path, detail: step.detail.clone() };
        match groups.iter_mut().find(|g| g.archive == archive) {
            Some(g) => g.changes.push(change),
            None => groups.push(Group { archive, changes: vec![change] }),
        }
    }
    let problems = report
        .blockers
        .iter()
        .map(|b| classify(b, true))
        .chain(report.warnings.iter().map(|w| classify(w, false)))
        .collect();
    Offer {
        name: m.name.trim().to_owned(),
        version: m.version.trim().to_owned(),
        author: m.author.trim().to_owned(),
        web: m.web.trim().to_owned(),
        description: m.description.trim().to_owned(),
        groups,
        problems,
    }
}

/// What the window shows.
pub(crate) fn view(state: &State) -> OivInstallView {
    let o = &state.offer;
    let mut rows = Vec::new();
    for (i, g) in o.groups.iter().enumerate() {
        let open = state.open.contains(&i);
        rows.push(OivRow {
            heading: true,
            index: i as i32,
            open,
            label: g.archive.as_str().into(),
            kind: 0,
            count: g.changes.len() as i32,
            detail: SharedString::new(),
        });
        if open {
            rows.extend(g.changes.iter().map(|c| OivRow {
                heading: false,
                index: i as i32,
                open: false,
                label: c.path.as_str().into(),
                kind: c.kind,
                count: 0,
                detail: c.detail.as_str().into(),
            }));
        }
    }
    let problems: Vec<OivProblem> = o
        .problems
        .iter()
        .map(|p| OivProblem {
            blocker: p.blocker,
            kind: p.kind,
            subject: p.subject.as_str().into(),
            technical: p.technical.as_str().into(),
        })
        .collect();
    let (stage, seconds, error, kept) = match &state.stage {
        Stage::Preview => (0, String::new(), String::new(), 0),
        Stage::Installing => (1, String::new(), String::new(), 0),
        Stage::Done { seconds } => (2, seconds.clone(), String::new(), 0),
        Stage::Failed { error, kept } => (3, String::new(), error.clone(), *kept as i32),
    };
    OivInstallView {
        stage,
        name: o.name.as_str().into(),
        version: o.version.as_str().into(),
        author: o.author.as_str().into(),
        web: o.web.as_str().into(),
        description: o.description.as_str().into(),
        changes: o.changes() as i32,
        archives: o.groups.len() as i32,
        kinds: ModelRc::new(VecModel::from(o.kinds().to_vec())),
        rows: ModelRc::new(VecModel::from(rows)),
        problems: ModelRc::new(VecModel::from(problems)),
        blockers: o.blockers() as i32,
        seconds: seconds.into(),
        error: error.into(),
        kept,
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// The window, kept for the next time once it was opened.
    static WINDOW: RefCell<Option<OivInstallWindow>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

pub(crate) fn window() -> Option<OivInstallWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(ComponentHandle::clone_strong))
}

fn refresh() {
    if let (Some(v), Some(win)) = (with_state(|s| view(s)), window()) {
        win.set_view(v);
    }
}

fn installing() -> bool {
    with_state(|s| s.stage == Stage::Installing) == Some(true)
}

/// Shows a package in the window: its preview, ready to install.
pub(crate) fn show(ui: &AppWindow, offer: Offer) {
    // A package that is being installed is not replaced by another.
    if installing() {
        return;
    }
    let win = match window() {
        Some(w) => w,
        None => {
            let Ok(win) = OivInstallWindow::new() else { return };
            wire(&win, ui);
            WINDOW.with(|w| *w.borrow_mut() = Some(win.clone_strong()));
            win
        }
    };
    STATE.with(|s| *s.borrow_mut() = Some(State::new(offer)));
    win.set_tab(0);
    win.set_technical(false);
    win.set_unlock_visible(false);
    win.set_theme_mode(ui.get_theme_mode());
    win.set_edit_mode(ui.get_edit_mode());
    win.set_overlay_folder(ui.get_overlay_folder());
    let path = with_app(|a| a.game_dir.clone()).and_then(|d| rage_mods::mods_dir(&d));
    win.set_overlay_path(path.map(|p| p.display().to_string()).unwrap_or_default().into());
    win.set_mono_font(ui.get_mono_font());
    crate::accent::apply(&win);
    refresh();
    let _ = win.show();
}

fn wire(win: &OivInstallWindow, ui: &AppWindow) {
    let main = ui.as_weak();
    win.on_action(move |what, value| with_ui(&main, |ui| action(ui, &what, value)));
    let main = ui.as_weak();
    win.on_set_edit_mode(move |on| with_ui(&main, |ui| ui.set_edit_mode(on)));
    // Closing the window leaves the package, unless it is being installed.
    win.window().on_close_requested(|| {
        if installing() {
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        STATE.with(|s| *s.borrow_mut() = None);
        with_app(|a| a.package = None);
        slint::CloseRequestResponse::HideWindow
    });
}

fn close() {
    if installing() {
        return;
    }
    STATE.with(|s| *s.borrow_mut() = None);
    with_app(|a| a.package = None);
    if let Some(win) = window() {
        let _ = win.hide();
    }
}

/// A button of the window (see `OivInstallWindow` in `oiv_install.slint`); `ui` is the main window.
fn action(ui: &AppWindow, what: &str, value: i32) {
    match what {
        "close" => close(),
        "install" => crate::mods_ui::install_package(ui),
        "group" => {
            with_state(|s| s.toggle(usize::try_from(value).unwrap_or(usize::MAX)));
            refresh();
        }
        "again" => {
            with_state(|s| s.stage = Stage::Preview);
            refresh();
        }
        "history" => {
            close();
            ui.invoke_show_history();
            bring_to_front(ui);
        }
        _ => log::warn!("unknown package window action {what}"),
    }
}

/// The installation started: the window shows that it is working.
pub(crate) fn set_installing() {
    with_state(|s| s.stage = Stage::Installing);
    refresh();
}

/// The installation finished: the window shows the result.
pub(crate) fn set_result(stage: Stage) {
    with_state(|s| s.stage = stage);
    refresh();
    if let Some(win) = window() {
        let _ = win.show();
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

#[cfg(test)]
mod tests;
