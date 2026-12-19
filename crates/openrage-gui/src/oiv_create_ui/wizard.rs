//! The wizard's steps and state ([`Wizard`]), the changes to choose from
//! ([`Selection`]), putting the package together ([`prepare`]) and what the
//! window shows ([`view`]): plain Rust, tested without a window.

use openrage_app::batch::{Game, game_of};
use openrage_app::oiv::export::{add_changes, add_folder};
use openrage_app::oiv::{PackageBuilder, PackageInfo};
use rage_mods::Change;

use super::details::Details;
use crate::*;

/// The top-level file a change belongs to: the path up to its first archive
/// (`update/update.rpf`), or the whole path of a loose file.
pub(crate) fn group_of(vpath: &str) -> &str {
    let mut end = 0;
    for part in vpath.split('/') {
        end += part.len();
        if part.to_ascii_lowercase().ends_with(".rpf") {
            return &vpath[..end];
        }
        end += 1;
    }
    vpath
}

/// The changes of the mods folder, grouped by top-level file, and which are chosen.
#[derive(Debug, Clone)]
pub(crate) struct Selection {
    pub(crate) changes: Vec<Change>,
    pub(crate) chosen: Vec<bool>,
    /// Each top-level file with the indices of its changes, in the order found.
    pub(crate) groups: Vec<(String, Vec<usize>)>,
}

impl Selection {
    /// Every change chosen.
    pub(crate) fn new(changes: Vec<Change>) -> Self {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, c) in changes.iter().enumerate() {
            let key = group_of(&c.vpath);
            match groups.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                Some((_, items)) => items.push(i),
                None => groups.push((key.to_owned(), vec![i])),
            }
        }
        Selection { chosen: vec![true; changes.len()], changes, groups }
    }

    pub(crate) fn count(&self) -> usize {
        self.chosen.iter().filter(|c| **c).count()
    }

    pub(crate) fn toggle_item(&mut self, i: usize) {
        if let Some(c) = self.chosen.get_mut(i) {
            *c = !*c;
        }
    }

    /// Chooses every change of group `g`, or none when all were chosen.
    pub(crate) fn toggle_group(&mut self, g: usize) {
        let Some((_, items)) = self.groups.get(g) else { return };
        let on = !items.iter().all(|i| self.chosen[*i]);
        for i in items {
            self.chosen[*i] = on;
        }
    }

    pub(crate) fn set_all(&mut self, on: bool) {
        self.chosen.iter_mut().for_each(|c| *c = on);
    }

    /// The chosen changes, in order.
    pub(crate) fn chosen_changes(&self) -> Vec<Change> {
        self.changes.iter().zip(&self.chosen).filter(|(_, c)| **c).map(|(ch, _)| ch.clone()).collect()
    }

    /// The rows of the list: a group with its changes below it; a group of a
    /// single change to the whole file is one row.
    pub(crate) fn rows(&self) -> Vec<OivChangeRow> {
        let kind = |c: &Change| ChangeKind::ALL.iter().position(|k| *k == c.kind).unwrap_or(0) as i32;
        let size = |c: &Change| if c.is_dir { String::new() } else { human_size(c.size) };
        let mut rows = Vec::new();
        for (g, (key, items)) in self.groups.iter().enumerate() {
            if let [only] = items.as_slice()
                && self.changes[*only].vpath == *key
            {
                let c = &self.changes[*only];
                rows.push(OivChangeRow {
                    group: false,
                    indented: false,
                    index: *only as i32,
                    label: c.vpath.as_str().into(),
                    kind: kind(c),
                    size: size(c).into(),
                    checked: self.chosen[*only],
                });
                continue;
            }
            let chosen = items.iter().filter(|i| self.chosen[**i]).count();
            rows.push(OivChangeRow {
                group: true,
                indented: false,
                index: g as i32,
                label: key.as_str().into(),
                kind: -1,
                size: format!("{chosen}/{}", items.len()).into(),
                checked: chosen == items.len(),
            });
            for i in items {
                let c = &self.changes[*i];
                let inner = c.vpath.get(key.len() + 1..).filter(|_| c.vpath.len() > key.len()).unwrap_or(&c.vpath);
                rows.push(OivChangeRow {
                    group: false,
                    indented: true,
                    index: *i as i32,
                    label: inner.into(),
                    kind: kind(c),
                    size: size(c).into(),
                    checked: self.chosen[*i],
                });
            }
        }
        rows
    }
}

/// A step of the wizard, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Source = 0,
    /// Choosing the changes of the mods folder; skipped for a folder.
    Changes = 1,
    Details = 2,
    Summary = 3,
}

impl Step {
    const ALL: [Step; 4] = [Step::Source, Step::Changes, Step::Details, Step::Summary];

    pub(crate) fn shown(source: Source) -> Vec<Step> {
        Self::ALL.into_iter().filter(|s| *s != Step::Changes || source == Source::Mods).collect()
    }

    pub(crate) fn next(self, source: Source) -> Option<Step> {
        Self::ALL.into_iter().skip_while(|s| *s != self).skip(1).find(|s| Self::shown(source).contains(s))
    }

    pub(crate) fn back(self, source: Source) -> Option<Step> {
        Self::ALL.into_iter().rev().skip_while(|s| *s != self).skip(1).find(|s| Self::shown(source).contains(s))
    }
}

/// What goes into the package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The changes of the mods folder of the open GTA V game.
    Mods = 0,
    /// A folder laid out like the game.
    Folder = 1,
}

/// The changes of the mods folder.
#[derive(Debug, Clone, Default)]
pub(crate) enum Changes {
    #[default]
    None,
    Loading {
        done: usize,
        total: usize,
        current: String,
    },
    Ready(Selection),
    Failed(String),
}

/// The package put together for the summary, ready to be saved.
#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    pub(crate) builder: Arc<PackageBuilder>,
    /// The changes (mods folder) or files (folder) in it.
    pub(crate) count: usize,
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) enum PrepareState {
    #[default]
    None,
    Preparing,
    Ready(Prepared),
    Failed(String),
}

/// What to put into the package, handed to the background.
#[derive(Debug, Clone)]
pub(crate) enum Job {
    Mods { game: PathBuf, changes: Vec<Change> },
    Folder { folder: PathBuf, game: Option<PathBuf> },
}

/// Puts the package together (in the background).
pub(crate) fn prepare(info: PackageInfo, job: &Job, keys: Option<Arc<GtaVKeys>>) -> anyhow::Result<Prepared> {
    let mut builder = PackageBuilder::new(info);
    let (count, warnings) = match job {
        Job::Mods { game, changes } => (changes.len(), add_changes(&mut builder, game, keys, changes)?),
        Job::Folder { folder, game } => (add_folder(&mut builder, folder, game.as_deref())?, Vec::new()),
    };
    if builder.is_empty() {
        anyhow::bail!("nothing to put into the package");
    }
    Ok(Prepared { builder: Arc::new(builder), count, warnings })
}

/// The wizard's state.
#[derive(Debug, Clone)]
pub(crate) struct Wizard {
    pub(crate) step: Step,
    /// The open game when it is GTA V: its mods folder can be the source.
    pub(crate) game: Option<PathBuf>,
    pub(crate) source: Source,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) changes: Changes,
    /// Counts the searches for changes started; the result of an older one is dropped.
    pub(crate) load_id: u64,
    pub(crate) details: Details,
    pub(crate) prepared: PrepareState,
    pub(crate) prepare_id: u64,
    /// The package is being saved.
    pub(crate) running: bool,
    pub(crate) error: String,
}

impl Wizard {
    /// A new wizard; `game` is the open game folder, used only when it is GTA V.
    pub(crate) fn new(game: Option<PathBuf>) -> Self {
        let game = game.filter(|g| matches!(game_of(g), Game::Gta5(_)));
        Wizard {
            step: Step::Source,
            source: if game.is_some() { Source::Mods } else { Source::Folder },
            game,
            folder: None,
            changes: Changes::None,
            load_id: 0,
            details: Details::new(""),
            prepared: PrepareState::None,
            prepare_id: 0,
            running: false,
            error: String::new(),
        }
    }

    /// Something that goes into the package changed: it is put together again.
    fn changed(&mut self) {
        self.prepared = PrepareState::None;
    }

    /// The changes of the mods folder go into the package (when a GTA V game is open).
    pub(crate) fn choose_mods(&mut self) {
        if self.game.is_some() && self.source != Source::Mods {
            self.source = Source::Mods;
            self.changed();
        }
    }

    /// A folder laid out like the game goes into the package; Next waits for the folder
    /// ([`Wizard::choose_folder`]).
    pub(crate) fn choose_folder_source(&mut self) {
        if self.source != Source::Folder {
            self.source = Source::Folder;
            self.changed();
        }
    }

    /// `folder` is the folder laid out like the game, and the source.
    pub(crate) fn choose_folder(&mut self, folder: PathBuf) {
        if self.details.info.name.is_empty()
            && let Some(name) = folder.file_name()
        {
            self.details.info.name = name.to_string_lossy().into_owned();
        }
        self.folder = Some(folder);
        self.source = Source::Folder;
        self.changed();
    }

    pub(crate) fn selection_mut(&mut self) -> Option<&mut Selection> {
        match &mut self.changes {
            Changes::Ready(s) => {
                self.prepared = PrepareState::None;
                Some(s)
            }
            _ => None,
        }
    }

    pub(crate) fn edit_details(&mut self, field: &str, value: &str) {
        if self.details.edit(field, value) {
            self.changed();
        }
    }

    pub(crate) fn set_icon(&mut self, name: String, data: Vec<u8>) {
        self.details.set_icon(name, data);
        self.changed();
    }

    pub(crate) fn remove_icon(&mut self) {
        self.details.remove_icon();
        self.changed();
    }

    /// Marks a search for changes as running and returns its number and the
    /// game, when the changes are needed and not known yet.
    pub(crate) fn start_load(&mut self) -> Option<(u64, PathBuf)> {
        let game = self.game.clone().filter(|_| self.source == Source::Mods)?;
        if !matches!(self.changes, Changes::None) {
            return None;
        }
        self.load_id += 1;
        self.changes = Changes::Loading { done: 0, total: 0, current: String::new() };
        Some((self.load_id, game))
    }

    pub(crate) fn load_progress(&mut self, id: u64, done: usize, total: usize, current: String) {
        if id == self.load_id && matches!(self.changes, Changes::Loading { .. }) {
            self.changes = Changes::Loading { done, total, current };
        }
    }

    /// The result of search `id`; dropped when a newer one was started since.
    pub(crate) fn load_done(&mut self, id: u64, result: Result<Vec<Change>, String>) {
        if id != self.load_id || !matches!(self.changes, Changes::Loading { .. }) {
            return;
        }
        self.changes = match result {
            Ok(changes) => Changes::Ready(Selection::new(changes)),
            Err(e) => Changes::Failed(e),
        };
        self.changed();
    }

    /// What goes into the package, if the source is complete.
    pub(crate) fn job(&self) -> Option<Job> {
        match self.source {
            Source::Mods => match &self.changes {
                Changes::Ready(s) if s.count() > 0 => {
                    Some(Job::Mods { game: self.game.clone()?, changes: s.chosen_changes() })
                }
                _ => None,
            },
            Source::Folder => Some(Job::Folder { folder: self.folder.clone()?, game: self.game.clone() }),
        }
    }

    /// Marks putting the package together as running and returns its number,
    /// the details and what goes in, when the summary needs it.
    pub(crate) fn start_prepare(&mut self) -> Option<(u64, PackageInfo, Job)> {
        if self.step != Step::Summary || !matches!(self.prepared, PrepareState::None) {
            return None;
        }
        let job = self.job()?;
        self.prepare_id += 1;
        self.prepared = PrepareState::Preparing;
        Some((self.prepare_id, self.details.package_info(), job))
    }

    pub(crate) fn prepare_done(&mut self, id: u64, result: Result<Prepared, String>) {
        if id != self.prepare_id || !matches!(self.prepared, PrepareState::Preparing) {
            return;
        }
        self.prepared = match result {
            Ok(p) => PrepareState::Ready(p),
            Err(e) => PrepareState::Failed(e),
        };
    }

    /// Whether the current step is complete: Next (or Save on the summary) can be pressed.
    pub(crate) fn can_next(&self) -> bool {
        if self.running {
            return false;
        }
        match self.step {
            Step::Source => match self.source {
                Source::Mods => self.game.is_some(),
                Source::Folder => self.folder.is_some(),
            },
            Step::Changes => matches!(&self.changes, Changes::Ready(s) if s.count() > 0),
            Step::Details => self.details.problem().is_none(),
            Step::Summary => self.details.problem().is_none() && matches!(self.prepared, PrepareState::Ready(_)),
        }
    }

    pub(crate) fn next(&mut self) -> bool {
        match self.step.next(self.source).filter(|_| self.can_next()) {
            Some(step) => {
                self.step = step;
                self.error.clear();
                true
            }
            None => false,
        }
    }

    pub(crate) fn back(&mut self) -> bool {
        match self.step.back(self.source).filter(|_| !self.running) {
            Some(step) => {
                self.step = step;
                self.error.clear();
                true
            }
            None => false,
        }
    }
}

/// What the dialog shows for `w`.
pub(crate) fn view(w: &Wizard) -> OivCreateView {
    let shown = Step::shown(w.source);
    let number = shown.iter().position(|s| *s == w.step).map_or(1, |i| i + 1);
    let (loading, done, total, current) = match &w.changes {
        Changes::Loading { done, total, current } => (true, *done, *total, current.clone()),
        _ => (false, 0, 0, String::new()),
    };
    let (rows, change_count, selected) = match &w.changes {
        Changes::Ready(s) => (s.rows(), s.changes.len(), s.count()),
        _ => (Vec::new(), 0, 0),
    };
    let (count, warnings, prepare_error) = match &w.prepared {
        PrepareState::Ready(p) => (p.count, p.warnings.join("\n"), String::new()),
        PrepareState::Failed(e) => (0, String::new(), e.clone()),
        PrepareState::None | PrepareState::Preparing => (0, String::new(), String::new()),
    };
    OivCreateView {
        step: w.step as i32,
        step_number: number as i32,
        step_count: shown.len() as i32,
        can_mods: w.game.is_some(),
        source: w.source as i32,
        folder: w.folder.as_ref().map(|p| p.display().to_string()).unwrap_or_default().into(),
        loading,
        load_done: done as i32,
        load_total: total as i32,
        load_current: current.into(),
        load_error: match &w.changes {
            Changes::Failed(e) => e.as_str().into(),
            _ => SharedString::new(),
        },
        changes_ready: matches!(w.changes, Changes::Ready(_)),
        change_count: change_count as i32,
        selected_count: selected as i32,
        rows: ModelRc::new(VecModel::from(rows)),
        details: w.details.view(),
        preparing: matches!(w.prepared, PrepareState::Preparing),
        prepared_count: count as i32,
        prepare_warnings: warnings.into(),
        prepare_error: prepare_error.into(),
        can_back: w.step.back(w.source).is_some(),
        can_next: w.can_next(),
        running: w.running,
        error: w.error.as_str().into(),
    }
}

/// The status line after a package was saved.
pub(crate) fn saved_message(info: &PackageInfo, path: &Path, bytes: u64, count: usize, source: Source) -> String {
    let what = match source {
        Source::Mods => format!("{count} change(s)"),
        Source::Folder => format!("{count} file(s)"),
    };
    format!("Saved OpenIV package {} {}: {} ({what}, {})", info.name, info.version, path.display(), human_size(bytes))
}
