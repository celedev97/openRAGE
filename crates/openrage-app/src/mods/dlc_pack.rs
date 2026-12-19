//! New DLC packs for GTA V, laid out the way the game's own are.
//!
//! A pack is a `dlc.rpf` in `update/x64/dlcpacks/<name>/` with two manifests at
//! its root:
//!
//! - `setup2.xml` (`SSetupData`): the device name `dlc_<name>`, the manifest
//!   to read (`content.xml`) and the change sets the game enables at start-up.
//! - `content.xml` (`CDataFileMgr__ContentsOfDataFileXml`): every data file of
//!   the pack with its type, and the change set that enables them.
//!
//! The game loads a pack only when `update/update.rpf/common/data/dlclist.xml`
//! lists it (`dlcpacks:/<name>/`). For a pack in the game folder, both the
//! pack and the changed list go into the mods folder as one step of the
//! journal, so one undo removes the pack again.
//!
//! Files are sorted by what they are (see [`Kind`]): known vehicle metadata
//! goes where the game's own packs keep it, stream files (models, textures,
//! maps) into one archive inside the pack.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rage_crypto::GtaVKeys;
use rage_rpf::{ArchiveWriter, entry_for, vfs};

use crate::batch::{Game, game_of};
use crate::journal::Journal;
use crate::mods::install::{self, Op};
use crate::mods::new_archive::{self, Placement};
use crate::mods::oiv::build::{PackageBuilder, PackageInfo};
use crate::mods::oiv::package::Append;

mod plan;

pub use self::plan::{Plan, plan};

/// Where the game keeps DLC packs, relative to the game folder.
pub const DLCPACKS: &str = "update/x64/dlcpacks";
/// The archive holding the list of packs the game loads.
pub const DLCLIST_ARCHIVE: &str = "update/update.rpf";
/// The list of packs inside [`DLCLIST_ARCHIVE`].
pub const DLCLIST_PATH: &str = "common/data/dlclist.xml";
/// The default load order (the game's own packs use 1 to about 60; later
/// packs win where two change the same file).
pub const DEFAULT_ORDER: u32 = 30;
/// Longest pack name.
const MAX_NAME: usize = 32;

/// What a pack is for; decides where files go and what the manifest lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// Only the manifests: fill the pack afterwards.
    #[default]
    Empty,
    /// Add-on vehicles: `vehicles.meta`, `carcols.meta`, `carvariations.meta`,
    /// `handling.meta`, `vehiclelayouts.meta`, `dlctext.meta` and the models
    /// and textures (`.yft`, `.ytd`).
    Vehicles,
    /// Models, textures, collisions and maps, loaded from one archive.
    Stream,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Empty, Kind::Vehicles, Kind::Stream];

    /// The name used on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Empty => "empty",
            Kind::Vehicles => "vehicles",
            Kind::Stream => "stream",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(id))
    }

    /// Whether the kind needs a folder with content.
    pub fn needs_source(self) -> bool {
        self != Kind::Empty
    }
}

/// What to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    /// The pack's name: lowercase letters, digits and `_`, starting with a letter.
    pub name: String,
    pub kind: Kind,
    /// The folder whose files go into the pack.
    pub source: Option<PathBuf>,
    /// The load order written into `setup2.xml`.
    pub order: u32,
    /// For a pack in the game folder: add it to `dlclist.xml`.
    pub add_to_list: bool,
}

impl Spec {
    pub fn new(name: &str, kind: Kind) -> Self {
        Spec { name: name.to_owned(), kind, source: None, order: DEFAULT_ORDER, add_to_list: true }
    }

    fn device(&self) -> String {
        format!("dlc_{}", self.name)
    }

    fn change_set(&self) -> String {
        format!("{}_AUTOGEN", self.name.to_ascii_uppercase())
    }
}

/// Checks a pack name (see [`Spec::name`]).
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("the pack needs a name");
    }
    if name.len() > MAX_NAME {
        bail!("{name}: a pack name has at most {MAX_NAME} characters");
    }
    if !name.starts_with(|c: char| c.is_ascii_lowercase()) {
        bail!("{name}: a pack name starts with a lowercase letter");
    }
    if let Some(c) = name.chars().find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')) {
        bail!("{name}: a pack name has only lowercase letters, digits and _ (not {c:?})");
    }
    Ok(())
}

/// One data file the manifest lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFile {
    /// Path inside the pack, e.g. `common/data/handling.meta`.
    pub path: String,
    /// The game's file type, e.g. `HANDLING_FILE`.
    pub file_type: &'static str,
}

impl DataFile {
    fn is_archive(&self) -> bool {
        self.file_type == "RPF_FILE"
    }

    /// The path as the manifest writes it: `dlc_<name>:/…`, with `%PLATFORM%` for `x64`.
    fn mount_path(&self, device: &str) -> String {
        let path = self.path.strip_prefix("x64/").map_or_else(|| self.path.clone(), |p| format!("%PLATFORM%/{p}"));
        format!("{device}:/{path}")
    }
}

/// `setup2.xml` of the pack.
pub fn setup2_xml(spec: &Spec) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<SSetupData>
  <deviceName>{device}</deviceName>
  <datFile>content.xml</datFile>
  <timeStamp>01/01/2026 00:00:00</timeStamp>
  <nameHash>{name}</nameHash>
  <contentChangeSets />
  <contentChangeSetGroups>
    <Item>
      <NameHash>GROUP_STARTUP</NameHash>
      <ContentChangeSets>
        <Item>{change_set}</Item>
      </ContentChangeSets>
    </Item>
  </contentChangeSetGroups>
  <startupScript />
  <scriptCallstackSize value="0" />
  <type>EXTRACONTENT_COMPAT_PACK</type>
  <order value="{order}" />
  <minorOrder value="0" />
  <isLevelPack value="false" />
  <dependencyPackHash />
  <requiredVersion />
  <subPackCount value="0" />
</SSetupData>
"#,
        device = spec.device(),
        name = spec.name,
        change_set = spec.change_set(),
        order = spec.order,
    )
}

/// `content.xml` of the pack, listing `data_files`.
pub fn content_xml(spec: &Spec, data_files: &[DataFile]) -> String {
    let device = spec.device();
    let mut items = String::new();
    let mut enable = String::new();
    for f in data_files {
        let mount = f.mount_path(&device);
        items.push_str(&format!(
            "    <Item>\n      <filename>{mount}</filename>\n      <fileType>{}</fileType>\n      <overlay value=\"false\" />\n      <disabled value=\"true\" />\n      <persistent value=\"{}\" />\n    </Item>\n",
            f.file_type,
            f.is_archive()
        ));
        enable.push_str(&format!("        <Item>{mount}</Item>\n"));
    }
    let data_files = if items.is_empty() {
        "  <dataFiles />\n".to_owned()
    } else {
        format!("  <dataFiles>\n{items}  </dataFiles>\n")
    };
    let enable = if enable.is_empty() {
        "      <filesToEnable />\n".to_owned()
    } else {
        format!("      <filesToEnable>\n{enable}      </filesToEnable>\n")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<CDataFileMgr__ContentsOfDataFileXml>
  <disabledFiles />
  <includedXmlFiles />
  <includedDataFiles />
{data_files}  <contentChangeSets>
    <Item>
      <changeSetName>{change_set}</changeSetName>
      <mapChangeSetData />
      <filesToInvalidate />
      <filesToDisable />
{enable}    </Item>
  </contentChangeSets>
  <patchFiles />
</CDataFileMgr__ContentsOfDataFileXml>
"#,
        change_set = spec.change_set(),
    )
}

/// The line `dlclist.xml` needs for the pack.
pub fn list_item(name: &str) -> String {
    format!("dlcpacks:/{name}/")
}

/// `list` with the pack added before `</Paths>`; `None` if it is listed already.
pub fn add_to_list(list: &str, name: &str) -> Result<Option<String>> {
    let item = list_item(name);
    let lower = list.to_ascii_lowercase();
    if lower.contains(&format!(">{}<", item.to_ascii_lowercase())) {
        return Ok(None);
    }
    let end = lower.rfind("</paths>").context("dlclist.xml has no </Paths>")?;
    // On a line of its own, indented one more than the closing tag; else right before it.
    let line_start = list[..end].rfind('\n').map_or(0, |i| i + 1);
    let before = &list[line_start..end];
    let mut out = String::with_capacity(list.len() + item.len() + 32);
    if before.trim().is_empty() {
        out.push_str(&list[..line_start]);
        out.push_str(&format!("{before}\t<Item>{item}</Item>\n"));
        out.push_str(&list[line_start..]);
    } else {
        out.push_str(&list[..end]);
        out.push_str(&format!("<Item>{item}</Item>"));
        out.push_str(&list[end..]);
    }
    Ok(Some(out))
}

/// The archive for `dlc.rpf`: the manifests and the planned files.
pub fn build(spec: &Spec, plan: &Plan) -> Result<ArchiveWriter> {
    let mut w = ArchiveWriter::new();
    for (path, data) in contents(spec, plan)? {
        w.add_raw(&path, entry_for(&path, data)?);
    }
    if spec.kind == Kind::Empty {
        // The folders the game's packs use, so the pack can be filled in place.
        w.add_dir("common/data");
        w.add_dir("x64");
    }
    Ok(w)
}

/// The files of `dlc.rpf` by their path in it: the manifests, the planned
/// files and the stream archive built from its files.
fn contents(spec: &Spec, plan: &Plan) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = vec![
        ("setup2.xml".to_owned(), setup2_xml(spec).into_bytes()),
        ("content.xml".to_owned(), content_xml(spec, &plan.data_files).into_bytes()),
    ];
    let stream = plan.data_files.iter().find(|d| d.is_archive()).map(|d| d.path.clone());
    let mut inner = ArchiveWriter::new();
    for (path, dest) in &plan.files {
        let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        match stream.as_deref().and_then(|s| dest.strip_prefix(s)).and_then(|p| p.strip_prefix('/')) {
            Some(name) => inner.add_raw(name, entry_for(name, data)?),
            None => out.push((dest.clone(), data)),
        }
    }
    if let Some(stream) = stream {
        out.push((stream, inner.build()?));
    }
    Ok(out)
}

/// Where a pack goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// Into the game (its mods folder), at `update/x64/dlcpacks/<name>/dlc.rpf`.
    Game,
    /// Into `<folder>/<name>/dlc.rpf`, e.g. to share it.
    Folder(PathBuf),
    /// Into an OpenIV package (`.oiv`) at `path`, to share it: installing it
    /// puts the pack into the game and, with [`Spec::add_to_list`], adds it to
    /// `dlclist.xml`.
    Package { path: PathBuf, info: PackageInfo },
}

/// What was created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedPack {
    /// The `dlc.rpf` written.
    pub path: PathBuf,
    /// Whether `dlclist.xml` was changed (in the mods folder).
    pub listed: bool,
    /// Files put into the pack.
    pub files: usize,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

/// Whether the game already has a pack named `name` (in its folder or the mods folder).
pub fn exists_in_game(game_dir: &Path, name: &str) -> bool {
    let rel = format!("{DLCPACKS}/{name}");
    let mods = rage_mods::mods_dir(game_dir);
    vfs::find_case_insensitive(game_dir, &rel).is_some()
        || mods.is_some_and(|m| vfs::find_case_insensitive(&m, &rel).is_some())
}

/// Creates the pack: plans it, writes `dlc.rpf` and, for [`Destination::Game`]
/// with [`Spec::add_to_list`], adds it to `dlclist.xml`, all as one step of
/// the journal.
pub fn create(
    game_dir: Option<&Path>,
    keys: Option<Arc<GtaVKeys>>,
    spec: &Spec,
    dest: &Destination,
) -> Result<CreatedPack> {
    let plan = plan(spec)?;
    let writer = build(spec, &plan)?;
    match dest {
        Destination::Package { path, info } => create_package(spec, plan, path, info),
        Destination::Folder(folder) => create_in_folder(game_dir, spec, plan, &writer, folder),
        Destination::Game => create_in_game(game_dir, keys, spec, plan, &writer),
    }
}

/// [`Destination::Package`].
fn create_package(spec: &Spec, plan: Plan, path: &Path, info: &PackageInfo) -> Result<CreatedPack> {
    let builder = package(spec, &plan, info.clone())?;
    let bytes = builder.write(path)?;
    Ok(CreatedPack {
        path: path.to_owned(),
        listed: spec.add_to_list,
        files: plan.file_count(),
        bytes,
        warnings: plan.warnings,
    })
}

/// [`Destination::Folder`].
fn create_in_folder(
    game_dir: Option<&Path>,
    spec: &Spec,
    plan: Plan,
    writer: &ArchiveWriter,
    folder: &Path,
) -> Result<CreatedPack> {
    let path = new_archive::absolute(&folder.join(&spec.name).join("dlc.rpf"))?;
    if let Some(game) = game_dir
        && path.starts_with(new_archive::absolute(game)?)
    {
        bail!("{} is in the game folder; choose the game as the destination instead", path.display());
    }
    let placement = Placement::File(path.clone());
    let path = new_archive::target_path(None, &placement, false)?;
    let bytes = new_archive::write_placed(&path, &placement, writer, None, "")?;
    Ok(CreatedPack { path, listed: false, files: plan.file_count(), bytes, warnings: plan.warnings })
}

/// [`Destination::Game`].
fn create_in_game(
    game_dir: Option<&Path>,
    keys: Option<Arc<GtaVKeys>>,
    spec: &Spec,
    plan: Plan,
    writer: &ArchiveWriter,
) -> Result<CreatedPack> {
    let game_dir = game_dir.context("no game folder to put the pack into")?;
    check_game(game_dir, &spec.name)?;
    // Read the list first: a pack that cannot be listed is not written.
    let list = spec.add_to_list.then(|| read_list(game_dir, keys.clone())).transpose()?;
    let (path, bytes, journal) = write_to_game(game_dir, spec, writer)?;
    let listed = list_in_game(game_dir, keys, &spec.name, list.as_deref(), &journal)?;
    Ok(CreatedPack { path, listed, files: plan.file_count(), bytes, warnings: plan.warnings })
}

/// Whether a pack named `name` can go into the game.
fn check_game(game_dir: &Path, name: &str) -> Result<()> {
    if !matches!(game_of(game_dir), Game::Gta5(_)) {
        bail!("DLC packs can only be created for GTA V so far");
    }
    if exists_in_game(game_dir, name) {
        bail!("the game already has a pack named {name}");
    }
    Ok(())
}

/// Writes `dlc.rpf` into the mods folder as a new step of the journal;
/// returns its path, its size and the journal of that step.
fn write_to_game(game_dir: &Path, spec: &Spec, writer: &ArchiveWriter) -> Result<(PathBuf, u64, Journal)> {
    let placement = Placement::Mods(format!("{DLCPACKS}/{}/dlc.rpf", spec.name));
    let path = new_archive::target_path(Some(game_dir), &placement, false)?;
    let mods = rage_mods::mods_dir(game_dir).context("no mods folder")?;
    let step = Journal::new(&mods).step_name(&format!("New DLC pack {}", spec.name));
    let journal = Journal::new(&mods).one_step(&step);
    let description = format!("Created DLC pack {}", spec.name);
    let bytes = new_archive::write_placed(&path, &placement, writer, Some(&journal), &description)?;
    Ok((path, bytes, journal))
}

/// Adds the pack `name` to the mods folder's `dlclist.xml` (`list`, if it is
/// to be listed) in the step of `journal`; on failure that step is undone.
/// Returns whether the list was changed.
fn list_in_game(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    name: &str,
    list: Option<&str>,
    journal: &Journal,
) -> Result<bool> {
    let Some(list) = list else { return Ok(false) };
    let Some(new_list) = add_to_list(list, name)? else { return Ok(false) };
    let ops = [(DLCLIST_PATH.to_owned(), Op::Set(new_list.into_bytes()))];
    let applied =
        install::apply_in(game_dir, keys, DLCLIST_ARCHIVE, &ops, &format!("Added {name} to dlclist.xml"), journal);
    if let Err(e) = applied {
        // Leave nothing half done: the pack without its entry is taken back.
        let _ = journal.undo_last();
        return Err(e.context("adding the pack to dlclist.xml"));
    }
    Ok(true)
}

/// An OpenIV package that installs the pack (as an archive it creates, so
/// it goes into the mods folder) and, with [`Spec::add_to_list`], adds it to
/// `dlclist.xml`.
pub fn package(spec: &Spec, plan: &Plan, info: PackageInfo) -> Result<PackageBuilder> {
    let mut builder = PackageBuilder::new(info);
    let pack = format!("{DLCPACKS}/{}/dlc.rpf", spec.name);
    builder.create_archive(&pack)?;
    for (path, data) in contents(spec, plan)? {
        builder.add(&format!("{pack}/{path}"), data)?;
    }
    if spec.add_to_list {
        let item = format!("<Item>{}</Item>", list_item(&spec.name));
        builder.xml_add(
            &format!("{DLCLIST_ARCHIVE}/{DLCLIST_PATH}"),
            "/SMandatoryPacksData/Paths",
            Append::Last,
            &item,
        )?;
    }
    Ok(builder)
}

/// The current `dlclist.xml`: the mods folder's copy if there is one, else the game's.
pub fn read_list(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Result<String> {
    let rel = format!("{DLCLIST_ARCHIVE}/{DLCLIST_PATH}");
    let mut roots = Vec::new();
    if let Some(mods) = rage_mods::mods_dir(game_dir) {
        roots.push(mods);
    }
    roots.push(game_dir.to_owned());
    for root in roots {
        if vfs::find_case_insensitive(&root, DLCLIST_ARCHIVE).is_none() {
            continue;
        }
        let node = vfs::resolve(&root, &rel, keys.clone()).with_context(|| format!("reading {rel}"))?;
        let bytes = match node {
            vfs::Node::ArchiveFile(rpf, id) => rpf.read(id)?,
            _ => bail!("{rel} is not a file in an archive"),
        };
        let text = String::from_utf8_lossy(&bytes);
        return Ok(text.trim_start_matches('\u{feff}').to_owned());
    }
    bail!("the game has no {DLCLIST_ARCHIVE}")
}
