//! The wizard's steps and state ([`Wizard`]), what its window shows
//! ([`view`]) and the status line after creating a pack: plain Rust, tested
//! without a window.

use openrage_app::batch::{Game, game_of};
use openrage_app::dlc_pack::{self, CreatedPack, DEFAULT_ORDER, DLCPACKS, Destination, Kind, Plan, Spec};

use crate::oiv_create_ui::Details;
use crate::*;

/// A step of the wizard, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Name,
    Kind,
    /// The folder with the pack's files; skipped for an empty pack.
    Content,
    Options,
    /// What the package says about itself; only when the pack is saved as one.
    Package,
    Summary,
}

impl Step {
    pub(crate) const ALL: [Step; 6] =
        [Step::Name, Step::Kind, Step::Content, Step::Options, Step::Package, Step::Summary];

    /// The steps a pack of `kind` goes through; `package`: it is saved as an OpenIV package.
    pub(crate) fn shown(kind: Kind, package: bool) -> Vec<Step> {
        Self::ALL
            .into_iter()
            .filter(|s| (*s != Step::Content || kind.needs_source()) && (*s != Step::Package || package))
            .collect()
    }

    /// The step after this one; `None` on the last.
    pub(crate) fn next(self, kind: Kind, package: bool) -> Option<Step> {
        Self::ALL.into_iter().skip_while(|s| *s != self).skip(1).find(|s| Self::shown(kind, package).contains(s))
    }

    /// The step before this one; `None` on the first.
    pub(crate) fn back(self, kind: Kind, package: bool) -> Option<Step> {
        Self::ALL.into_iter().rev().skip_while(|s| *s != self).skip(1).find(|s| Self::shown(kind, package).contains(s))
    }
}

/// Where the pack goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Into the mods folder of the open GTA V game.
    Game = 0,
    /// Into a folder of the user's choice.
    Folder = 1,
    /// Into an OpenIV package, saved where the user chooses when creating it.
    Package = 2,
}

/// What keeps a name from being used (`dlc_pack.slint` shows a text for each).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameProblem {
    Empty = 1,
    Invalid = 2,
    /// The game (or its mods folder) already has a pack of that name: it
    /// cannot go into the game, but into a folder or a package.
    Taken = 3,
}

/// What is wrong with `name`, if anything; `game` is the GTA V folder the pack may go into.
pub(crate) fn name_problem(name: &str, game: Option<&Path>) -> Option<NameProblem> {
    if name.is_empty() {
        Some(NameProblem::Empty)
    } else if dlc_pack::check_name(name).is_err() {
        Some(NameProblem::Invalid)
    } else if game.is_some_and(|g| dlc_pack::exists_in_game(g, name)) {
        Some(NameProblem::Taken)
    } else {
        None
    }
}

/// Where the files of the content folder go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum PlanState {
    /// Not planned (yet, or again after the name or kind changed).
    #[default]
    None,
    Planning,
    Ready(Plan),
    Failed(String),
}

/// What happens to `dlclist.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListState {
    Added = 0,
    /// The pack goes into the game but the user turned listing off.
    Off = 1,
    /// The pack is saved outside the game.
    Outside = 2,
    /// The package adds the pack to the list when it is installed.
    PackageAdds = 3,
    /// The package leaves the list alone.
    PackageOff = 4,
}

/// The wizard's state.
#[derive(Debug, Clone)]
pub(crate) struct Wizard {
    pub(crate) step: Step,
    pub(crate) name: String,
    pub(crate) name_problem: Option<NameProblem>,
    pub(crate) kind: Kind,
    pub(crate) source: Option<PathBuf>,
    pub(crate) plan: PlanState,
    /// Counts the plans started; the result of an older one is dropped.
    pub(crate) plan_id: u64,
    /// The open game when it is GTA V: the pack can go into it.
    pub(crate) game: Option<PathBuf>,
    pub(crate) place: Place,
    pub(crate) folder: Option<PathBuf>,
    /// What the package says about itself, for [`Place::Package`].
    pub(crate) details: Details,
    /// The package name was edited: it no longer follows the pack's name.
    pub(crate) details_named: bool,
    pub(crate) add_to_list: bool,
    pub(crate) order: u32,
    /// The pack is being created.
    pub(crate) running: bool,
    /// Why creating the pack failed.
    pub(crate) error: String,
}

impl Wizard {
    /// A new wizard; `game` is the open game folder, used only when it is GTA V.
    pub(crate) fn new(game: Option<PathBuf>) -> Self {
        let game = game.filter(|g| matches!(game_of(g), Game::Gta5(_)));
        Wizard {
            step: Step::Name,
            name: String::new(),
            name_problem: Some(NameProblem::Empty),
            kind: Kind::Empty,
            source: None,
            plan: PlanState::None,
            plan_id: 0,
            place: if game.is_some() { Place::Game } else { Place::Folder },
            game,
            folder: None,
            details: Details::new(""),
            details_named: false,
            add_to_list: true,
            order: DEFAULT_ORDER,
            running: false,
            error: String::new(),
        }
    }

    pub(crate) fn set_name(&mut self, name: &str) {
        self.name_problem = name_problem(name, self.game.as_deref());
        if name != self.name {
            // The stream archive inside the pack is named after it.
            self.plan = PlanState::None;
            self.name = name.to_owned();
        }
        if !self.details_named {
            self.details.info.name = name.to_owned();
        }
    }

    pub(crate) fn set_kind(&mut self, kind: Kind) {
        if kind != self.kind {
            self.kind = kind;
            self.plan = PlanState::None;
        }
    }

    /// Uses `dir` as the content folder; the plan for it is started with [`Wizard::start_plan`].
    pub(crate) fn set_source(&mut self, dir: PathBuf) {
        self.source = Some(dir);
        self.plan = PlanState::None;
    }

    /// Marks a plan as running and returns its number and what to plan, when
    /// there is a content folder and no plan for it yet.
    pub(crate) fn start_plan(&mut self) -> Option<(u64, Spec)> {
        if !self.kind.needs_source() || self.source.is_none() || self.plan != PlanState::None {
            return None;
        }
        self.plan_id += 1;
        self.plan = PlanState::Planning;
        Some((self.plan_id, self.spec()))
    }

    /// The result of plan `id`; dropped when a newer one was started since.
    pub(crate) fn plan_done(&mut self, id: u64, result: Result<Plan, String>) {
        if id != self.plan_id || self.plan != PlanState::Planning {
            return;
        }
        self.plan = match result {
            Ok(plan) => PlanState::Ready(plan),
            Err(e) => PlanState::Failed(e),
        };
    }

    /// The pack goes into the game (when a GTA V game is open).
    pub(crate) fn choose_game(&mut self) {
        if self.game.is_some() {
            self.place = Place::Game;
        }
    }

    /// The pack goes into a folder; Next waits for the folder ([`Wizard::choose_folder`]).
    pub(crate) fn choose_folder_place(&mut self) {
        self.place = Place::Folder;
    }

    /// The pack goes into `folder`.
    pub(crate) fn choose_folder(&mut self, folder: PathBuf) {
        self.folder = Some(folder);
        self.place = Place::Folder;
    }

    /// The pack is saved as an OpenIV package.
    pub(crate) fn choose_package(&mut self) {
        self.place = Place::Package;
    }

    /// A field of the package details changed.
    pub(crate) fn edit_details(&mut self, field: &str, value: &str) {
        if self.details.edit(field, value) && field == "name" {
            self.details_named = true;
        }
    }

    pub(crate) fn to_game(&self) -> bool {
        self.place == Place::Game && self.game.is_some()
    }

    /// Where the pack goes, for the game or a folder; a package gets its path when it is saved
    /// (see [`Wizard::package_destination`]).
    pub(crate) fn destination(&self) -> Option<Destination> {
        match self.place {
            Place::Game => self.game.as_ref().map(|_| Destination::Game),
            Place::Folder => self.folder.clone().map(Destination::Folder),
            Place::Package => None,
        }
    }

    /// The package at `path`, with the details entered.
    pub(crate) fn package_destination(&self, path: PathBuf) -> Destination {
        Destination::Package { path, info: self.details.package_info() }
    }

    /// Whether the place is complete: a game without a pack of that name, a folder, or a package.
    pub(crate) fn place_ready(&self) -> bool {
        match self.place {
            Place::Game => self.destination().is_some() && self.name_problem != Some(NameProblem::Taken),
            Place::Folder => self.destination().is_some(),
            Place::Package => true,
        }
    }

    pub(crate) fn package(&self) -> bool {
        self.place == Place::Package
    }

    /// What to create.
    pub(crate) fn spec(&self) -> Spec {
        Spec {
            name: self.name.clone(),
            kind: self.kind,
            source: if self.kind.needs_source() { self.source.clone() } else { None },
            order: self.order,
            add_to_list: self.place != Place::Folder && self.add_to_list,
        }
    }

    /// Whether the current step is complete: Next (or Create on the summary) can be pressed.
    pub(crate) fn can_next(&self) -> bool {
        !self.running && self.step_ready(self.step)
    }

    /// Whether `step` is complete; the summary needs all steps before it.
    fn step_ready(&self, step: Step) -> bool {
        match step {
            Step::Name => self.name_ok(),
            Step::Kind => true,
            Step::Content => self.content_ready(),
            Step::Options => self.place_ready(),
            Step::Package => self.details_ok(),
            Step::Summary => {
                [Step::Name, Step::Content, Step::Options, Step::Package].into_iter().all(|s| self.step_ready(s))
            }
        }
    }

    /// A name the game has already is fine for a folder or a package.
    fn name_ok(&self) -> bool {
        matches!(self.name_problem, None | Some(NameProblem::Taken))
    }

    fn content_ready(&self) -> bool {
        !self.kind.needs_source() || matches!(self.plan, PlanState::Ready(_))
    }

    fn details_ok(&self) -> bool {
        !self.package() || self.details.problem().is_none()
    }

    /// Goes to the next step if the current one is complete.
    pub(crate) fn next(&mut self) -> bool {
        match self.step.next(self.kind, self.package()).filter(|_| self.can_next()) {
            Some(step) => {
                self.step = step;
                self.error.clear();
                true
            }
            None => false,
        }
    }

    pub(crate) fn back(&mut self) -> bool {
        match self.step.back(self.kind, self.package()).filter(|_| !self.running) {
            Some(step) => {
                self.step = step;
                self.error.clear();
                true
            }
            None => false,
        }
    }

    /// The `dlc.rpf` that will be written, if the destination is known.
    pub(crate) fn target(&self) -> Option<PathBuf> {
        let pack = Path::new(&self.name).join("dlc.rpf");
        match self.destination()? {
            Destination::Game => {
                let game = self.game.as_deref()?;
                Some(game.join(rage_mods::overlay::folder_name(game)).join(DLCPACKS).join(pack))
            }
            Destination::Folder(folder) => Some(folder.join(pack)),
            Destination::Package { path, .. } => Some(path),
        }
    }

    pub(crate) fn list_state(&self) -> ListState {
        match (self.place, self.add_to_list) {
            (Place::Package, true) => ListState::PackageAdds,
            (Place::Package, false) => ListState::PackageOff,
            _ if !self.to_game() => ListState::Outside,
            (_, true) => ListState::Added,
            (_, false) => ListState::Off,
        }
    }
}

/// What the dialog shows for `w`.
pub(crate) fn view(w: &Wizard) -> DlcPackView {
    let shown = Step::shown(w.kind, w.package());
    let number = shown.iter().position(|s| *s == w.step).map_or(1, |i| i + 1);
    let (plan_count, plan_files, plan_warnings, plan_error) = match &w.plan {
        PlanState::Ready(plan) => {
            let files: Vec<SharedString> = plan.files.iter().map(|(_, dest)| dest.as_str().into()).collect();
            (plan.file_count(), files, plan.warnings.join("\n"), String::new())
        }
        PlanState::Failed(e) => (0, Vec::new(), String::new(), e.clone()),
        PlanState::None | PlanState::Planning => (0, Vec::new(), String::new(), String::new()),
    };
    let display = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    DlcPackView {
        step: w.step as i32,
        step_number: number as i32,
        step_count: shown.len() as i32,
        name_problem: w.name_problem.map_or(0, |p| p as i32),
        kind: Kind::ALL.iter().position(|k| *k == w.kind).unwrap_or(0) as i32,
        source: display(&w.source).into(),
        planning: w.plan == PlanState::Planning,
        plan_count: plan_count as i32,
        plan_files: ModelRc::new(VecModel::from(plan_files)),
        plan_warnings: plan_warnings.into(),
        plan_error: plan_error.into(),
        can_to_game: w.game.is_some(),
        place: if w.place == Place::Game && w.game.is_none() { Place::Folder as i32 } else { w.place as i32 },
        folder: display(&w.folder).into(),
        add_to_list: w.add_to_list,
        target: display(&w.target()).into(),
        list_state: w.list_state() as i32,
        details: w.details.view(),
        can_back: w.step.back(w.kind, w.package()).is_some(),
        can_next: w.can_next(),
        running: w.running,
        error: w.error.as_str().into(),
    }
}

/// The status line after a pack was created; `asked_list`: listing it in `dlclist.xml` was asked for.
pub(crate) fn created_message(name: &str, created: &CreatedPack, dest: &Destination, asked_list: bool) -> String {
    let (path, files, size) = (created.path.display(), created.files, human_size(created.bytes));
    let mut msg = match dest {
        Destination::Package { .. } => {
            format!("Created OpenIV package {path} with DLC pack {name} ({files} file(s), {size})")
        }
        _ => format!("Created DLC pack {name}: {path} ({files} file(s), {size})"),
    };
    msg.push_str(match (dest, created.listed, asked_list) {
        (Destination::Package { .. }, true, _) => "; installing it adds the pack to dlclist.xml",
        (Destination::Package { .. }, false, _) => "; installing it leaves dlclist.xml as it is",
        (Destination::Folder(_), ..) => " — outside the game folder, so it is not shown here",
        (Destination::Game, true, _) => "; added to dlclist.xml",
        (Destination::Game, false, true) => "; dlclist.xml already lists it",
        (Destination::Game, false, false) => "; not added to dlclist.xml, so the game does not load it yet",
    });
    if !created.warnings.is_empty() {
        msg.push_str(&format!(" — {} warning(s): {}", created.warnings.len(), created.warnings.join("; ")));
    }
    msg
}
