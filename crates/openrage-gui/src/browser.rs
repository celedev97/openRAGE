//! UI-independent browsing logic: folder listings, the folder tree and history.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::legend;
use rage_crypto::GtaVKeys;
use rage_mods::Origin;
use rage_rpf::vfs::{self, Node};
use rage_rpf::{EntryId, EntryKind, Rpf7, RpfError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Dir,
    Archive,
    File,
    Resource,
    /// A texture inside an opened texture dictionary.
    Texture,
    /// A sound inside an opened audio container.
    Sound,
    /// An RDR2 ped's outfit file (`.ymt` in a `metapeds*.rpf` archive):
    /// metadata that also opens as the ped put together from its parts.
    Ped,
}

impl ItemKind {
    pub fn is_container(self) -> bool {
        matches!(self, Self::Dir | Self::Archive)
    }
}

/// How an item relates to the mods folder (overlay view only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A game file replaced by a file in `mods`.
    Replaced,
    /// Exists only in `mods`.
    New,
    /// A game folder with modded files somewhere below it.
    ContainsMods,
    /// Inside a modded archive: not in the original.
    Added,
    /// Inside a modded archive: differs from the original.
    Changed,
    /// In the original, but removed by the mod (shown greyed out).
    Removed,
}

impl Mark {
    /// Every mark, for the legend.
    pub const ALL: [Mark; 6] =
        [Self::Replaced, Self::New, Self::ContainsMods, Self::Added, Self::Changed, Self::Removed];

    pub fn label(self) -> &'static str {
        match self {
            Self::Replaced => "mod",
            Self::New => "new",
            Self::ContainsMods => "has mods",
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Removed => "removed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    pub size: u64,
    pub info: String,
    /// Entry inside the current archive (None for items on disk and search hits).
    pub entry: Option<EntryId>,
    /// Full virtual path, set for search hits (which come from many places).
    pub vpath: Option<String>,
    pub mark: Option<Mark>,
    /// Shown in the location column instead of the path (history entries).
    pub detail: Option<String>,
}

/// Where a listing comes from.
#[derive(Clone)]
pub enum Location {
    Disk(PathBuf),
    Archive(Arc<Rpf7>, EntryId),
    /// A folder inside a Red Dead Redemption 2 archive (read-only).
    Rpf8(Arc<rage_rpf::Rpf8>, String),
    /// A folder of a GTA VI archive (read-only).
    Rpf9(Arc<rage_rpf::Rpf9>, String),
    /// A folder inside a GTA IV archive (`.img`, RPF2/RPF3; read-only).
    Gta4(Arc<rage_rpf::Gta4Archive>, rage_rpf::Gta4EntryId),
    /// Results of a search; `summary` describes hash lookups etc.
    Search {
        query: String,
        summary: String,
    },
    /// All changes made by the mods folder.
    Changes {
        summary: String,
    },
    /// The change journal of the mods folder.
    History,
    /// An opened texture dictionary (`.ytd`); items are its textures in order.
    Textures {
        dict: Arc<rage_formats::ytd::TextureDictionary>,
        /// The textures of a particle dictionary (`.ypt`) or a loose file: shown and exported, not changed.
        read_only: bool,
        /// The textures of a loose GTA V file (FiveM-style `stream` folder), which are never written.
        loose: bool,
    },
    /// An opened audio container (`.awc`); items are its sounds (or its one
    /// multi-channel stream).
    Audio {
        awc: Arc<rage_formats::awc::Awc>,
    },
}

/// Whether a file name is a video the preview plays.
pub fn is_video(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".bk2") || lower.ends_with(".bik")
}

/// Whether a file name is an audio container that can be opened like a folder.
pub fn is_audio(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".awc")
}

/// Whether a file name is a texture dictionary that can be opened like a folder.
pub fn is_texture_dict(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".ytd") || lower.ends_with(".ypt") || lower.ends_with(".wtd") || lower.ends_with(".#td")
}

/// Whether a file on disk is a loose GTA V model or texture dictionary (as in a FiveM `stream` folder).
pub fn is_loose_gta5(path: &Path) -> bool {
    let name = path.to_string_lossy();
    (openrage_app::textures::gta5_model_ext(&name).is_some() || name.to_ascii_lowercase().ends_with(".ytd"))
        && openrage_app::textures::is_loose_resource(path)
}

/// Whether `listing` shows the textures of a loose file, which cannot be changed.
pub fn is_loose_textures(listing: &Listing) -> bool {
    matches!(listing.location, Location::Textures { loose: true, .. })
}

/// GTA VI texture pools (`.ttpf`): they open as folders of [`POOL_PAGE`]
/// textures each.
pub fn is_texture_pool(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".ttpf")
}

/// Textures per folder of a texture pool: as many as are read at once.
const POOL_PAGE: usize = 64;

/// For `…/pool.ttpf/000128-000191`: the pool's path and the first texture.
fn pool_page(vpath: &str) -> Option<(&str, usize)> {
    let (pool, page) = vpath.rsplit_once('/')?;
    let (from, to) = page.split_once('-')?;
    let numeric = |s: &str| s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit());
    (is_texture_pool(pool) && numeric(from) && numeric(to)).then(|| Some((pool, from.parse().ok()?))).flatten()
}

fn pool_error(vpath: &str, e: rage_formats::ttpf::TtpfError) -> RpfError {
    RpfError::BadResource { path: vpath.to_owned(), reason: e.to_string() }
}

/// A texture pool: its pages as folders.
fn list_pool(vpath: String, file: &Path, origin: Origin) -> Result<Listing, RpfError> {
    let pool = rage_formats::ttpf::Pool::open(file).map_err(|e| pool_error(&vpath, e))?;
    let items = (0..pool.len())
        .step_by(POOL_PAGE)
        .map(|from| {
            let to = (from + POOL_PAGE).min(pool.len()) - 1;
            Item {
                name: format!("{from:06}-{to:06}"),
                kind: ItemKind::Dir,
                size: 0,
                info: legend::textures(to - from + 1),
                entry: None,
                vpath: None,
                mark: None,
                detail: None,
            }
        })
        .collect();
    Ok(Listing { vpath, origin, location: Location::Disk(file.to_path_buf()), items })
}

/// A page of a texture pool as a texture dictionary (read-only). Textures
/// that cannot be read are left out and counted in the dictionary's errors.
fn list_pool_page(vpath: String, file: &Path, from: usize, origin: Origin) -> Result<Listing, RpfError> {
    let pool = rage_formats::ttpf::Pool::open(file).map_err(|e| pool_error(&vpath, e))?;
    let (mut textures, mut errors) = (Vec::new(), Vec::new());
    for index in (from..pool.len()).take(POOL_PAGE) {
        match pool.texture(index, None) {
            Ok(t) => textures.push(t),
            Err(e) => errors.push(format!("{index:06}: {e}")),
        }
    }
    let dict = rage_formats::ytd::TextureDictionary {
        textures,
        errors,
        layout: rage_formats::ytd::Layout::Enhanced,
        version: 0,
        root: Vec::new(),
        stored: Vec::new(),
    };
    Ok(texture_listing(vpath, dict, origin, true))
}

/// Particle dictionaries open like texture dictionaries, read-only.
pub fn is_particles(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".ypt")
}

/// Last segment of `<model>.wdr/textures`: the textures inside a GTA IV model.
pub const MODEL_TEXTURES: &str = "textures";

/// The model whose own textures `vpath` lists (`…/x.wdr/textures` → `…/x.wdr`).
pub fn model_of_textures(vpath: &str) -> Option<&str> {
    let model = vpath.strip_suffix(MODEL_TEXTURES)?.strip_suffix('/')?;
    openrage_app::textures::is_model(model).then_some(model)
}

/// The file texture edits go to: the model for its textures, else the dictionary itself.
pub fn texture_owner(vpath: &str) -> &str {
    model_of_textures(vpath).unwrap_or(vpath)
}

/// The virtual path of the mod change list.
pub const CHANGES_PATH: &str = "!mods";
/// The virtual path of the change journal.
pub const HISTORY_PATH: &str = "!history";

/// Virtual paths starting with `?` are searches.
pub fn search_query(vpath: &str) -> Option<&str> {
    vpath.strip_prefix('?').map(str::trim).filter(|q| !q.is_empty())
}

pub struct Listing {
    /// Normalized virtual path (`/`-separated, no leading or trailing slash).
    pub vpath: String,
    /// Where the listed folder comes from in the overlay view.
    pub origin: Origin,
    pub location: Location,
    pub items: Vec<Item>,
}

pub fn normalize(vpath: &str) -> String {
    if vpath.starts_with('?') || vpath.starts_with('!') {
        return vpath.trim().to_owned();
    }
    vpath.replace('\\', "/").split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
}

pub fn parent(vpath: &str) -> Option<String> {
    if vpath.is_empty() || vpath.starts_with('?') || vpath.starts_with('!') {
        return None;
    }
    Some(vpath.rsplit_once('/').map(|(p, _)| p.to_owned()).unwrap_or_default())
}

pub fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() { name.to_owned() } else { format!("{parent}/{name}") }
}

/// Shortens a path from the front, keeping whole trailing segments:
/// `update/x64/dlcpacks/mpbeach/dlc.rpf/common/data` → `…/mpbeach/dlc.rpf/common/data`.
pub fn shorten_front(path: &str, max_chars: usize) -> String {
    if path.chars().count() <= max_chars {
        return path.to_owned();
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut len = 2; // "…/"
    for seg in path.rsplit('/') {
        let add = seg.chars().count() + usize::from(!kept.is_empty());
        if len + add > max_chars && !kept.is_empty() {
            break;
        }
        len += add;
        kept.push(seg);
    }
    kept.reverse();
    format!("…/{}", kept.join("/"))
}

/// Compact location for search results: the DLC pack (if any) followed by
/// the tail of the path, e.g. `mpheist4: …/data/lang/germandlc.rpf`.
pub fn short_location(path: &str, max_chars: usize) -> String {
    let segs: Vec<&str> = path.split('/').collect();
    let dlc = segs.windows(2).rev().find(|w| matches!(w[0], "dlcpacks" | "dlc_patch")).map(|w| w[1]);
    match dlc {
        Some(name) => {
            let rest = path.split_once(&format!("/{name}/")).map_or("", |(_, r)| r);
            let rest = rest.strip_prefix("dlc.rpf/").or_else(|| rest.strip_prefix("dlc1.rpf/")).unwrap_or(rest);
            if rest.is_empty() {
                return format!("{name} (DLC pack)");
            }
            format!("{name}: {}", shorten_front(rest, max_chars.saturating_sub(name.len() + 2).max(12)))
        }
        None => shorten_front(path, max_chars),
    }
}

fn last_segment(vpath: &str) -> String {
    vpath.rsplit('/').next().unwrap_or_default().to_owned()
}

/// What a listing lookup needs besides the path: the game folder, the keys and the overlay switch.
struct ListCtx<'a> {
    game_dir: &'a Path,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
}

impl ListCtx<'_> {
    fn resolve(&self, p: &str) -> Result<(Node, Origin), RpfError> {
        if self.overlay {
            rage_mods::resolve(self.game_dir, p, self.keys.clone())
        } else {
            Ok((vfs::resolve(self.game_dir, p, self.keys.clone())?, Origin::Base))
        }
    }

    fn list(&self, vpath: &str) -> Result<(Listing, Option<String>), RpfError> {
        list(self.game_dir, vpath, self.keys.clone(), self.overlay)
    }

    /// Lists the folder of `vpath` with the item `vpath` names selected.
    fn list_parent_selecting(&self, vpath: &str) -> Result<(Listing, Option<String>), RpfError> {
        let (listing, _) = self.list(&parent(vpath).unwrap_or_default())?;
        Ok((listing, Some(last_segment(vpath))))
    }
}

/// Resolves a virtual path the way listing it would: through the mods overlay, or as the game has it.
pub fn resolve(
    game_dir: &Path,
    vpath: &str,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
) -> Result<(Node, Origin), RpfError> {
    ListCtx { game_dir, keys, overlay }.resolve(vpath)
}

/// Lists a virtual path. If the path names a file, its folder is listed and
/// the file name is returned so the caller can select it.
///
/// With `overlay`, the game is shown as it sees itself with OpenIV.asi: files
/// in `mods` replace game files, and game folders merge with their `mods` counterpart.
pub fn list(
    game_dir: &Path,
    vpath: &str,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
) -> Result<(Listing, Option<String>), RpfError> {
    let vpath = normalize(vpath);
    let ctx = ListCtx { game_dir, keys, overlay };
    match ctx.resolve(&vpath) {
        Ok((node, origin)) => list_node(&ctx, vpath, node, origin),
        Err(e) => list_unresolved(&ctx, vpath, e),
    }
}

/// A path that does not resolve: it may still name something inside a container, a pool page or a model.
fn list_unresolved(ctx: &ListCtx, vpath: String, err: RpfError) -> Result<(Listing, Option<String>), RpfError> {
    let not_found = matches!(err, RpfError::NotFound(_));
    // `…/name.ytd/texture`, `…/model.ydr/textures/texture` or `…/name.awc/sound`: open the container and select
    // the item.
    if not_found && is_container_item(&vpath) {
        return ctx.list_parent_selecting(&vpath);
    }
    // `…/pool.ttpf/000000-000063`: a page of a GTA VI texture pool.
    if pool_page(&vpath).is_some() {
        return list_pool_page_path(ctx, vpath);
    }
    // `…/pool.ttpf/000000-000063/000012`: that page, with the texture selected.
    if parent(&vpath).is_some_and(|p| pool_page(&p).is_some()) {
        return ctx.list_parent_selecting(&vpath);
    }
    // `…/model/textures`: the textures inside a model (GTA IV .wdr, GTA V .ydr/.yft/.ydd).
    if not_found && model_of_textures(&vpath).is_some() {
        return list_model_textures(ctx, vpath);
    }
    Err(err)
}

/// Whether `vpath` names an item inside a texture dictionary (also a model's own) or audio container.
fn is_container_item(vpath: &str) -> bool {
    parent(vpath).is_some_and(|p| is_texture_dict(&p) || is_audio(&p) || model_of_textures(&p).is_some())
}

fn list_pool_page_path(ctx: &ListCtx, vpath: String) -> Result<(Listing, Option<String>), RpfError> {
    let (pool, from) = pool_page(&vpath).unwrap_or_default();
    let (Node::PlainFile(file), origin) = ctx.resolve(pool)? else { return Err(RpfError::NotFound(vpath)) };
    Ok((list_pool_page(vpath.clone(), &file, from, origin)?, None))
}

fn list_model_textures(ctx: &ListCtx, vpath: String) -> Result<(Listing, Option<String>), RpfError> {
    let model = model_of_textures(&vpath).unwrap_or_default();
    let no_textures = || RpfError::NotFound(format!("{model} has no textures of its own"));
    let (dict, origin) = match ctx.resolve(model)? {
        (Node::Gta4File(a, i), origin) => {
            (openrage_app::textures::gta4_model_textures(&a.read_resource(i)?).ok_or_else(no_textures)?, origin)
        }
        (Node::ArchiveFile(rpf, i), origin) => (
            openrage_app::textures::gta5_model_textures(&rpf.read_resource(i)?, model).ok_or_else(no_textures)?,
            origin,
        ),
        (Node::PlainFile(file), origin) if is_loose_gta5(&file) => {
            let dict = openrage_app::textures::loose_dictionary(&file).map_err(|_| no_textures())?;
            return Ok((loose_listing(vpath, dict, origin), None));
        }
        _ => return Err(RpfError::NotFound(vpath.clone())),
    };
    Ok((texture_listing(vpath, dict, origin, false), None))
}

fn list_node(ctx: &ListCtx, vpath: String, node: Node, origin: Origin) -> Result<(Listing, Option<String>), RpfError> {
    match node {
        Node::Dir(dir) => {
            let mut listing = list_disk(vpath, dir, origin)?;
            if ctx.overlay {
                merge_mods(ctx.game_dir, &mut listing);
            }
            Ok((listing, None))
        }
        Node::ArchiveDir(rpf, dir) => Ok((list_archive(vpath, rpf, dir, origin), None)),
        Node::Rpf8Dir(rpf, dir) => {
            let mut listing = list_rpf8(vpath, rpf, dir, origin);
            if ctx.overlay {
                merge_lml(ctx.game_dir, &mut listing);
            }
            Ok((listing, None))
        }
        Node::Rpf9Dir(rpf, dir) => Ok((list_rpf9(vpath, rpf, dir, origin)?, None)),
        Node::Gta4Dir(a, dir) => Ok((list_gta4(vpath, a, dir, origin), None)),
        file => list_file_node(ctx, vpath, file, origin),
    }
}

fn list_file_node(
    ctx: &ListCtx,
    vpath: String,
    node: Node,
    origin: Origin,
) -> Result<(Listing, Option<String>), RpfError> {
    match node {
        Node::ArchiveFile(rpf, id) => list_archive_file(ctx, vpath, rpf, id, origin),
        Node::Rpf8File(rpf, i) => list_rpf8_file(ctx, vpath, rpf, i, origin),
        Node::Rpf9File(rpf, i) => list_rpf9_file(ctx, vpath, rpf, i, origin),
        Node::PlainFile(file) => list_plain_file(ctx, vpath, file, origin),
        Node::Gta4File(a, i) => list_gta4_file(ctx, vpath, a, i, origin),
        // Files (and node kinds added later) list their folder, with the file selected.
        _ => ctx.list_parent_selecting(&vpath),
    }
}

fn list_archive_file(
    ctx: &ListCtx,
    vpath: String,
    rpf: Arc<Rpf7>,
    id: EntryId,
    origin: Origin,
) -> Result<(Listing, Option<String>), RpfError> {
    if is_texture_dict(&rpf.entry(id).name) && rpf.entry(id).resource_version().is_some() {
        Ok((list_textures(vpath, rpf, id, origin)?, None))
    } else if is_audio(&rpf.entry(id).name) {
        Ok((list_audio(vpath, rpf, id, origin, ctx.keys.as_deref())?, None))
    } else {
        ctx.list_parent_selecting(&vpath)
    }
}

fn list_rpf8_file(
    ctx: &ListCtx,
    vpath: String,
    rpf: Arc<rage_rpf::Rpf8>,
    i: usize,
    origin: Origin,
) -> Result<(Listing, Option<String>), RpfError> {
    if is_texture_dict(&rpf.entry_name(i)) && !rpf.entry_name(i).to_ascii_lowercase().ends_with(".ypt") {
        return Ok((list_rpf8_textures(vpath, rpf, i, origin)?, None));
    }
    if !is_audio(&rpf.entry_name(i)) {
        return ctx.list_parent_selecting(&vpath);
    }
    let entry = rpf.entries().and_then(|e| e.get(i)).ok_or_else(|| RpfError::NotFound(vpath.clone()))?;
    let data = rpf.read(entry)?;
    let awc = rage_formats::awc::Awc::parse_rdr2(data)
        .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: format!("{e:#}") })?;
    Ok((audio_listing(vpath, awc, origin), None))
}

fn list_rpf9_file(
    ctx: &ListCtx,
    vpath: String,
    rpf: Arc<rage_rpf::Rpf9>,
    i: usize,
    origin: Origin,
) -> Result<(Listing, Option<String>), RpfError> {
    if is_texture_dict(&vpath) {
        let dict = openrage_app::textures::gta6_dictionary(&rpf, i)
            .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: format!("{e:#}") })?;
        Ok((texture_listing(vpath, dict, origin, true), None))
    } else if is_audio(&vpath) {
        let awc = rage_formats::awc::Awc::parse(rpf.read_at(i)?, None)
            .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: format!("{e:#}") })?;
        Ok((audio_listing(vpath, awc, origin), None))
    } else {
        ctx.list_parent_selecting(&vpath)
    }
}

fn list_plain_file(
    ctx: &ListCtx,
    vpath: String,
    file: PathBuf,
    origin: Origin,
) -> Result<(Listing, Option<String>), RpfError> {
    if is_texture_pool(&vpath) {
        return Ok((list_pool(vpath, &file, origin)?, None));
    }
    // Read-only: texture edits are written into archives.
    if is_texture_dict(&vpath) && is_loose_gta5(&file) {
        let dict = openrage_app::textures::loose_dictionary(&file)
            .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: format!("{e:#}") })?;
        return Ok((loose_listing(vpath, dict, origin), None));
    }
    // An RDR2 dictionary replaced in lml/replace: a loose RSC8 file.
    if !(is_texture_dict(&vpath) && rage_mods::overlay::is_rdr2(ctx.game_dir)) {
        return ctx.list_parent_selecting(&vpath);
    }
    let res = std::fs::read(&file)
        .ok()
        .and_then(|b| rage_rpf::rpf8::parse_resource_file(&b))
        .ok_or_else(|| RpfError::BadResource { path: vpath.clone(), reason: "not an RSC8 resource".into() })?;
    let dict = rage_formats::ytd::parse_rdr2(&res)
        .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: e.to_string() })?;
    let read_only = is_particles(&vpath);
    Ok((texture_listing(vpath, dict, origin, read_only), None))
}

fn list_gta4_file(
    ctx: &ListCtx,
    vpath: String,
    a: Arc<rage_rpf::Gta4Archive>,
    i: rage_rpf::Gta4EntryId,
    origin: Origin,
) -> Result<(Listing, Option<String>), RpfError> {
    if !(is_texture_dict(&a.entry(i).name) && a.entry(i).resource_type().is_some()) {
        return ctx.list_parent_selecting(&vpath);
    }
    let dict = rage_formats::ytd::parse_gta4(&a.read_resource(i)?)
        .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: e.to_string() })?;
    // GTA IV dictionaries can be changed.
    Ok((texture_listing(vpath, dict, origin, false), None))
}

/// Marks the items of `listing` that `mod_items` replace or contain, and lists the ones they add.
fn apply_mod_items(listing: &mut Listing, mod_items: Vec<Item>) {
    for m in mod_items {
        match listing.items.iter_mut().find(|i| i.name.eq_ignore_ascii_case(&m.name)) {
            Some(existing) if m.kind == ItemKind::Dir => existing.mark = Some(Mark::ContainsMods),
            Some(existing) => {
                existing.size = m.size;
                existing.mark = Some(Mark::Replaced);
            }
            None => listing.items.push(Item { mark: Some(Mark::New), ..m }),
        }
    }
}

/// RDR2: marks the files of a game archive's folder that `lml/replace`
/// replaces, and lists the ones it adds.
fn merge_lml(game_dir: &Path, listing: &mut Listing) {
    if listing.origin != Origin::Merged {
        return;
    }
    let Some(dir) = rage_mods::overlay_path(game_dir, &listing.vpath).filter(|p| p.is_dir()) else { return };
    let Ok(Listing { items: mod_items, .. }) = list_disk(listing.vpath.clone(), dir, Origin::Mods) else { return };
    apply_mod_items(listing, mod_items);
}

/// Adds the `mods` counterpart of a disk folder to its listing and marks items.
fn merge_mods(game_dir: &Path, listing: &mut Listing) {
    merge_mods_inner(game_dir, listing);
    // OpenRAGE's journal folder inside `mods` is not part of the game.
    listing.items.retain(|i| !i.name.eq_ignore_ascii_case(rage_mods::overlay::OPENRAGE_FOLDER));
}

fn merge_mods_inner(game_dir: &Path, listing: &mut Listing) {
    let Some(mods) = rage_mods::mods_dir(game_dir) else { return };
    if listing.vpath.is_empty() {
        listing.items.retain(|i| !i.name.eq_ignore_ascii_case(rage_mods::overlay::folder_name(game_dir)));
    }
    // RDR2's lml/replace mirrors the insides of archives, not the game
    // folder: it is merged into archive listings instead (`merge_lml`).
    if rage_mods::overlay::is_rdr2(game_dir) {
        return;
    }

    if listing.origin == Origin::Mods {
        listing.items.iter_mut().for_each(|i| i.mark = Some(Mark::New));
        return;
    }
    let Some(mod_dir) = vfs::find_case_insensitive(&mods, &listing.vpath).filter(|p| p.is_dir()) else { return };
    let Ok(Listing { items: mod_items, .. }) = list_disk(listing.vpath.clone(), mod_dir, Origin::Mods) else { return };
    apply_mod_items(listing, mod_items);
}

fn list_textures(vpath: String, rpf: Arc<Rpf7>, id: EntryId, origin: Origin) -> Result<Listing, RpfError> {
    let res = rpf.read_resource(id)?;
    let bad = |reason: String| RpfError::BadResource { path: vpath.clone(), reason };
    let read_only = is_particles(&rpf.entry(id).name);
    let dict = if read_only {
        let ptfx = rage_formats::ypt::parse(&res).map_err(|e| bad(e.to_string()))?;
        ptfx.textures.unwrap_or_else(|| rage_formats::ytd::TextureDictionary {
            textures: Vec::new(),
            errors: Vec::new(),
            layout: rage_formats::ytd::Layout::Enhanced,
            version: res.version,
            root: Vec::new(),
            stored: Vec::new(),
        })
    } else {
        rage_formats::ytd::parse(&res).map_err(|e| bad(e.to_string()))?
    };
    let items = dict
        .textures
        .iter()
        .map(|t| Item {
            name: t.name.clone(),
            kind: ItemKind::Texture,
            size: t.data.len() as u64,
            info: legend::picture(t.width, t.height, &t.format.name()),
            entry: None,
            vpath: None,
            mark: None,
            detail: None,
        })
        .collect();
    Ok(Listing { vpath, origin, location: Location::Textures { dict: Arc::new(dict), read_only, loose: false }, items })
}

/// The textures of a loose GTA V file: read-only, and named as such.
fn loose_listing(vpath: String, dict: rage_formats::ytd::TextureDictionary, origin: Origin) -> Listing {
    let mut listing = texture_listing(vpath, dict, origin, true);
    if let Location::Textures { loose, .. } = &mut listing.location {
        *loose = true;
    }
    listing
}

/// The textures of a GTA IV or RDR2 dictionary, or of a model.
fn texture_listing(
    vpath: String,
    dict: rage_formats::ytd::TextureDictionary,
    origin: Origin,
    read_only: bool,
) -> Listing {
    let items = dict
        .textures
        .iter()
        .map(|t| Item {
            name: t.name.clone(),
            kind: ItemKind::Texture,
            size: t.data.len() as u64,
            info: legend::picture(t.width, t.height, &t.format.name()),
            entry: None,
            vpath: None,
            mark: None,
            detail: None,
        })
        .collect();
    Listing { vpath, origin, location: Location::Textures { dict: Arc::new(dict), read_only, loose: false }, items }
}

/// The textures of a Red Dead Redemption 2 texture dictionary (particle
/// dictionaries are read-only).
fn list_rpf8_textures(vpath: String, rpf: Arc<rage_rpf::Rpf8>, i: usize, origin: Origin) -> Result<Listing, RpfError> {
    let entry = rpf.entries().and_then(|e| e.get(i)).ok_or_else(|| RpfError::NotFound(vpath.clone()))?;
    let res = rpf.read_resource(entry)?;
    let dict = rage_formats::ytd::parse_rdr2(&res)
        .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: e.to_string() })?;
    let read_only = is_particles(&vpath);
    Ok(texture_listing(vpath, dict, origin, read_only))
}

fn list_audio(
    vpath: String,
    rpf: Arc<Rpf7>,
    id: EntryId,
    origin: Origin,
    keys: Option<&GtaVKeys>,
) -> Result<Listing, RpfError> {
    list_audio_data(vpath, rpf.read(id)?, origin, keys)
}

fn list_audio_data(vpath: String, data: Vec<u8>, origin: Origin, keys: Option<&GtaVKeys>) -> Result<Listing, RpfError> {
    let awc = openrage_app::audio::parse(data, keys)
        .map_err(|e| RpfError::BadResource { path: vpath.clone(), reason: format!("{e:#}") })?;
    Ok(audio_listing(vpath, awc, origin))
}

/// The sounds of an audio container as a listing.
fn audio_listing(vpath: String, awc: rage_formats::awc::Awc, origin: Origin) -> Listing {
    let item = |name: String, size: u64, info: String| Item {
        name,
        kind: ItemKind::Sound,
        size,
        info,
        entry: None,
        vpath: None,
        mark: None,
        detail: None,
    };
    let items = match &awc.stream_format {
        Some(f) => {
            let secs = awc.sounds.first().map_or(0.0, |s| s.duration_secs());
            let size = awc.chunk(0, rage_formats::awc::CHUNK_DATA).map_or(0, |c| c.size as u64);
            vec![item(
                format!("{} (stream)", last_segment(&vpath).trim_end_matches(".awc")),
                size,
                format!("{} · {}", seconds(secs), legend::channels(f.channels)),
            )]
        }
        None => awc
            .sounds
            .iter()
            .map(|s| {
                let stream = awc.streams.iter().position(|(sid, _)| *sid == s.id);
                let size =
                    stream.and_then(|i| awc.chunk(i, rage_formats::awc::CHUNK_DATA)).map_or(0, |c| c.size as u64);
                item(format!("{:08x}", s.id), size, seconds(s.duration_secs()))
            })
            .collect(),
    };
    Listing { vpath, origin, location: Location::Audio { awc: Arc::new(awc) }, items }
}

/// `83.4` → `1:23.4`.
pub fn seconds(secs: f32) -> String {
    let m = (secs / 60.0).floor() as u32;
    format!("{m}:{:04.1}", secs - m as f32 * 60.0)
}

fn list_disk(vpath: String, dir: PathBuf, origin: Origin) -> Result<Listing, RpfError> {
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir)?.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        items.push(disk_item(name, &meta, &entry.path()));
    }
    Ok(Listing { vpath, origin, location: Location::Disk(dir), items })
}

/// A folder, archive or file of a folder on disk.
pub(crate) fn disk_item(name: String, meta: &fs::Metadata, path: &Path) -> Item {
    let lower = name.to_ascii_lowercase();
    let kind = if meta.is_dir() {
        ItemKind::Dir
    } else if lower.ends_with(".rpf")
        || is_texture_pool(&lower)
        || (lower.ends_with(".img") && rage_rpf::Gta4Archive::file_is_gta4(path))
    {
        ItemKind::Archive
    } else if is_loose_gta5(path) {
        ItemKind::Resource
    } else {
        ItemKind::File
    };
    let size = if meta.is_dir() { 0 } else { meta.len() };
    Item { name, kind, size, info: String::new(), entry: None, vpath: None, mark: None, detail: None }
}

/// A folder inside an archive.
pub(crate) fn dir_item(name: String) -> Item {
    Item { name, kind: ItemKind::Dir, size: 0, info: String::new(), entry: None, vpath: None, mark: None, detail: None }
}

/// A folder of an RDR2 archive: folders from the entries' paths, nested
/// archives, files (unnamed ones under `hash/`).
fn list_rpf8(vpath: String, rpf: Arc<rage_rpf::Rpf8>, dir: String, origin: Origin) -> Listing {
    let (dirs, files) = rpf.list_dir(&dir);
    let mut items: Vec<Item> = dirs.into_iter().map(dir_item).collect();
    items.extend(files.into_iter().filter_map(|i| rpf8_item(&rpf, i)));
    Listing { vpath, origin, location: Location::Rpf8(rpf, dir), items }
}

/// A file or nested archive of an RDR2 archive (index into its entries).
pub(crate) fn rpf8_item(rpf: &rage_rpf::Rpf8, i: usize) -> Option<Item> {
    use rage_rpf::rpf8::Compression;
    let e = rpf.entries()?.get(i)?;
    let full = rpf.entry_name(i);
    let name = full.rsplit('/').next().unwrap_or(&full).to_owned();
    let (kind, info) = if e.ext_id == 0 {
        (ItemKind::Archive, String::new())
    } else {
        let mut info = Vec::new();
        if let Some(v) = e.resource_version() {
            info.push(legend::version(v));
        }
        match e.compression {
            Compression::Oodle => info.push(legend::OODLE.into()),
            Compression::Deflate => info.push(legend::DEFLATE.into()),
            _ => {}
        }
        if e.is_encrypted() {
            info.push(legend::ENCRYPTED.into());
        }
        let kind = if openrage_app::models::is_rdr2_ped_file(&name, rpf.display_name()) {
            info.insert(0, legend::PED.into());
            ItemKind::Ped
        } else if e.is_resource {
            ItemKind::Resource
        } else {
            ItemKind::File
        };
        (kind, info.join(", "))
    };
    Some(Item { name, kind, size: e.size(), info, entry: None, vpath: None, mark: None, detail: None })
}

/// A folder of a GTA VI archive. In the recovery view files are named by their
/// offset, in folders by what they look like.
fn list_rpf9(vpath: String, rpf: Arc<rage_rpf::Rpf9>, dir: String, origin: Origin) -> Result<Listing, RpfError> {
    let entries = rpf.entries()?;
    let (dirs, files) = rpf.list_dir(&entries, &dir);
    let mut items: Vec<Item> = dirs.into_iter().map(dir_item).collect();
    items.extend(files.into_iter().map(|i| rpf9_item(&rpf, &entries[i])));
    Ok(Listing { vpath, origin, location: Location::Rpf9(rpf, dir), items })
}

/// A recovered file or nested archive of a GTA VI archive.
pub(crate) fn rpf9_item(rpf: &rage_rpf::Rpf9, e: &rage_rpf::rpf9::Entry) -> Item {
    let full = rpf.entry_name(e);
    let info = match e.kind {
        rage_rpf::rpf9::Kind::Bink2 => legend::VIDEO.to_owned(),
        rage_rpf::rpf9::Kind::Awc => legend::SOUNDS.to_owned(),
        rage_rpf::rpf9::Kind::Zlib if e.streams > 1 => legend::chunks(e.streams),
        _ => String::new(),
    };
    // The entries known to be models open in the viewer.
    let kind = if rpf.is_archive(e) {
        ItemKind::Archive
    } else if openrage_app::models::is_model(&full) || rpf.resource_parts(e).is_some() {
        ItemKind::Resource
    } else {
        ItemKind::File
    };
    let name = full.rsplit('/').next().unwrap_or(&full).to_owned();
    Item { name, kind, size: e.size, info, entry: None, vpath: None, mark: None, detail: None }
}

/// A folder of a GTA IV archive: its folders, files and resources.
fn list_gta4(vpath: String, a: Arc<rage_rpf::Gta4Archive>, dir: rage_rpf::Gta4EntryId, origin: Origin) -> Listing {
    let items = a.children(dir).map(|id| gta4_item(&a, id)).collect();
    Listing { vpath, origin, location: Location::Gta4(a, dir), items }
}

/// A folder, file or resource of a GTA IV archive.
pub(crate) fn gta4_item(a: &rage_rpf::Gta4Archive, id: rage_rpf::Gta4EntryId) -> Item {
    let e = a.entry(id);
    let (kind, info) = if e.is_dir() {
        (ItemKind::Dir, String::new())
    } else if let Some(t) = e.resource_type() {
        (ItemKind::Resource, openrage_app::gta4::resource_type_name(t).to_owned())
    } else {
        match e.kind {
            rage_rpf::Gta4EntryKind::File { compressed: true, .. } => (ItemKind::File, legend::ZLIB.to_owned()),
            _ => (ItemKind::File, String::new()),
        }
    };
    Item { name: e.name.clone(), kind, size: e.size(), info, entry: None, vpath: None, mark: None, detail: None }
}

fn list_archive(vpath: String, rpf: Arc<Rpf7>, dir: EntryId, origin: Origin) -> Listing {
    let items = rpf.children(dir).map(|id| archive_item(&rpf, id)).collect();
    Listing { vpath, origin, location: Location::Archive(rpf, dir), items }
}

/// A folder, file or resource of an RPF7 archive.
pub(crate) fn archive_item(rpf: &Rpf7, id: EntryId) -> Item {
    let e = rpf.entry(id);
    let (kind, info) = match e.kind {
        EntryKind::Directory { .. } => (ItemKind::Dir, String::new()),
        EntryKind::Binary { .. } if e.is_archive() => (ItemKind::Archive, String::new()),
        EntryKind::Binary { stored_size, encrypted, .. } => {
            let mut info = Vec::new();
            if stored_size > 0 {
                info.push(legend::DEFLATE);
            }
            if encrypted {
                info.push(legend::ENCRYPTED);
            }
            (ItemKind::File, info.join(", "))
        }
        EntryKind::Resource { .. } => {
            (ItemKind::Resource, e.resource_version().map(legend::version).unwrap_or_default())
        }
    };
    Item { name: e.name.clone(), kind, size: e.size(), info, entry: Some(id), vpath: None, mark: None, detail: None }
}

/// Sort columns: 0 name, 1 type, 2 size, 3 info. Containers always come first.
pub fn sort_order(items: &[Item], column: i32, descending: bool, type_of: impl Fn(&Item) -> String) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..items.len()).collect();
    idx.sort_by(|&a, &b| {
        let (x, y) = (&items[a], &items[b]);
        let group = y.kind.is_container().cmp(&x.kind.is_container());
        let by_name = || x.name.to_lowercase().cmp(&y.name.to_lowercase());
        let ord = match column {
            1 => type_of(x).cmp(&type_of(y)).then_with(by_name),
            2 => x.size.cmp(&y.size).then_with(by_name),
            3 => x.info.cmp(&y.info).then_with(by_name),
            _ => by_name(),
        };
        group.then(if descending { ord.reverse() } else { ord })
    });
    idx
}

// ---------------------------------------------------------------------------
// Folder tree

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub name: String,
    pub vpath: String,
    pub depth: usize,
    pub kind: ItemKind,
    pub expandable: bool,
    pub expanded: bool,
}

#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<TreeNode>,
}

pub(crate) fn containers(
    game_dir: &Path,
    vpath: &str,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
) -> Vec<(String, ItemKind)> {
    let Ok((listing, None)) = list(game_dir, vpath, keys, overlay) else { return Vec::new() };
    let mut out: Vec<(String, ItemKind)> =
        listing.items.into_iter().filter(|i| i.kind.is_container()).map(|i| (i.name, i.kind)).collect();
    out.sort_by(|a, b| {
        (a.1 != ItemKind::Dir).cmp(&(b.1 != ItemKind::Dir)).then(a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    out
}

/// The tree nodes below `parent`, `depth` deep (slow for an archive: it is opened; run it off the UI thread).
pub(crate) fn read_children(
    game_dir: &Path,
    parent: &str,
    depth: usize,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
) -> Vec<TreeNode> {
    child_nodes(game_dir, parent, depth, keys, overlay)
}

/// The nodes of the folders and archives in `parent`, `depth` deep. A folder shows the arrow only if it holds a
/// folder or an archive itself; an archive always does (looking inside would mean opening it).
fn child_nodes(
    game_dir: &Path,
    parent: &str,
    depth: usize,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
) -> Vec<TreeNode> {
    containers(game_dir, parent, keys.clone(), overlay)
        .into_iter()
        .map(|(name, kind)| {
            let vpath = join(parent, &name);
            let expandable = kind != ItemKind::Dir || !containers(game_dir, &vpath, keys.clone(), overlay).is_empty();
            TreeNode { vpath, name, depth, kind, expandable, expanded: false }
        })
        .collect()
}

impl Tree {
    pub fn build(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, overlay: bool) -> Self {
        Self { nodes: child_nodes(game_dir, "", 0, keys, overlay) }
    }

    /// Expands or collapses node `idx` on this thread (the window reads the children in the background instead).
    #[cfg(test)]
    pub fn toggle(&mut self, idx: usize, game_dir: &Path, keys: Option<Arc<GtaVKeys>>, overlay: bool) {
        if self.nodes[idx].expanded { self.collapse(idx) } else { self.expand(idx, game_dir, keys, overlay) }
    }

    fn expand(&mut self, idx: usize, game_dir: &Path, keys: Option<Arc<GtaVKeys>>, overlay: bool) {
        let Some((vpath, depth)) = self.to_expand(idx) else { return };
        let children = child_nodes(game_dir, &vpath, depth, keys, overlay);
        self.insert_children(&vpath, children);
    }

    /// The place node `idx` stands for and the depth of its children, if it is collapsed and can be expanded.
    pub fn to_expand(&self, idx: usize) -> Option<(String, usize)> {
        let node = self.nodes.get(idx)?;
        (!node.expanded && node.expandable).then(|| (node.vpath.clone(), node.depth + 1))
    }

    /// Expands the node for `vpath` with `children` (read by [`read_children`], maybe off the UI thread); false
    /// when that node is gone or expanded meanwhile.
    pub fn insert_children(&mut self, vpath: &str, children: Vec<TreeNode>) -> bool {
        let Some(idx) = self.nodes.iter().position(|n| n.vpath == vpath && !n.expanded) else { return false };
        let node = &mut self.nodes[idx];
        node.expandable = !children.is_empty();
        node.expanded = !children.is_empty();
        self.nodes.splice(idx + 1..idx + 1, children);
        true
    }

    /// Collapses node `idx`, if it is expanded; true when it was.
    pub fn collapse_if_expanded(&mut self, idx: usize) -> bool {
        let expanded = self.nodes.get(idx).is_some_and(|n| n.expanded);
        if expanded {
            self.collapse(idx);
        }
        expanded
    }

    fn collapse(&mut self, idx: usize) {
        let depth = self.nodes[idx].depth;
        let end = self.nodes[idx + 1..].iter().position(|n| n.depth <= depth).map_or(self.nodes.len(), |p| idx + 1 + p);
        self.nodes.drain(idx + 1..end);
        self.nodes[idx].expanded = false;
    }

    /// Expands the ancestors of `vpath` and returns the node index for it, if shown.
    pub fn reveal(
        &mut self,
        vpath: &str,
        game_dir: &Path,
        keys: Option<Arc<GtaVKeys>>,
        overlay: bool,
    ) -> Option<usize> {
        let segments: Vec<&str> = vpath.split('/').filter(|s| !s.is_empty()).collect();
        let mut found = None;
        let mut prefix = String::new();
        for (i, seg) in segments.iter().enumerate() {
            prefix = join(&prefix, seg);
            let idx = self.nodes.iter().position(|n| n.vpath.eq_ignore_ascii_case(&prefix))?;
            found = Some(idx);
            if i + 1 < segments.len() {
                self.expand(idx, game_dir, keys.clone(), overlay);
            }
        }
        found
    }
}

// ---------------------------------------------------------------------------
// History

#[derive(Default)]
pub struct History {
    entries: Vec<String>,
    pos: usize,
}

impl History {
    pub fn push(&mut self, vpath: &str) {
        if self.entries.get(self.pos).is_some_and(|c| c == vpath) {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.pos + 1);
        }
        self.entries.push(vpath.to_owned());
        self.pos = self.entries.len() - 1;
    }

    pub fn back(&mut self) -> Option<String> {
        (self.pos > 0).then(|| {
            self.pos -= 1;
            self.entries[self.pos].clone()
        })
    }

    pub fn forward(&mut self) -> Option<String> {
        (self.pos + 1 < self.entries.len()).then(|| {
            self.pos += 1;
            self.entries[self.pos].clone()
        })
    }

    pub fn can_back(&self) -> bool {
        self.pos > 0
    }

    pub fn can_forward(&self) -> bool {
        self.pos + 1 < self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_helpers() {
        assert_eq!(normalize("\\x64a.rpf//data/"), "x64a.rpf/data");
        assert_eq!(parent("x64a.rpf/data").as_deref(), Some("x64a.rpf"));
        assert_eq!(parent("x64a.rpf").as_deref(), Some(""));
        assert_eq!(parent(""), None);
        assert_eq!(join("", "a"), "a");
        assert_eq!(shorten_front("a/b", 10), "a/b");
        assert_eq!(
            short_location("update/x64/dlcpacks/mpheist4/dlc.rpf/x64/data/lang/germandlc.rpf", 40),
            "mpheist4: x64/data/lang/germandlc.rpf"
        );
        assert_eq!(short_location("common.rpf/data/ai", 40), "common.rpf/data/ai");
        assert_eq!(short_location("update/x64/dlcpacks/mytest", 40), "mytest (DLC pack)");
        assert_eq!(
            shorten_front("update/x64/dlcpacks/mpbeach/dlc.rpf/common/data", 30),
            "…/mpbeach/dlc.rpf/common/data"
        );
    }

    #[test]
    fn history_navigation() {
        let mut h = History::default();
        h.push("");
        h.push("a");
        h.push("a/b");
        assert_eq!(h.back().as_deref(), Some("a"));
        h.push("c");
        assert!(!h.can_forward());
        assert_eq!(h.back().as_deref(), Some("a"));
        assert_eq!(h.back().as_deref(), Some(""));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward().as_deref(), Some("a"));
    }
}

#[cfg(test)]
mod helper_tests;
#[cfg(test)]
mod listing_tests;
