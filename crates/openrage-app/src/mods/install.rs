//! Writing changes into the OpenIV `mods` folder (RDR2: LML's `lml/replace`,
//! see [`crate::rdr2_install`]).
//!
//! A change to a file inside a game archive is written the OpenIV way: the
//! top-level archive is copied once to `mods/<same path>` (or the copy already
//! there is used) and then edited in place — new data is appended and the
//! table of contents rewritten, so even multi-gigabyte archives change in
//! milliseconds. Changes inside nested archives rebuild just that nested
//! archive. Every step is recorded in the [journal](crate::journal) and can be
//! undone.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rage_core::game::{Detection, Game};
use rage_crypto::GtaVKeys;
use rage_rpf::{ArchiveEditor, CommitStats, RawEntry, vfs};

use crate::journal::Journal;

mod copy;
mod ops;
pub use copy::{LooseFile, LooseRoot, copy_loose, duplicate_to_overlay, is_archive_name};
use ops::apply_ops;

/// A virtual path split into its top-level archive and the path inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Archive path relative to the game (and mods) folder, e.g. `x64e.rpf`.
    pub archive: String,
    /// Path inside that archive, e.g. `levels/gta5/vehicles.rpf/adder.ytd`.
    pub inner: String,
}

/// Splits `vpath` at its first `.rpf` file found in the game or mods folder.
/// `mods/…` prefixes are accepted and stripped.
pub fn split(game_dir: &Path, vpath: &str) -> Option<Target> {
    let mods = rage_mods::mods_dir(game_dir);
    let mut segs: Vec<&str> = vpath.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if segs.first().is_some_and(|s| s.eq_ignore_ascii_case(rage_mods::overlay::folder_name(game_dir))) {
        segs.remove(0);
    }
    for n in 1..=segs.len() {
        let prefix = segs[..n].join("/");
        // GTA IV image archives are edited as well.
        let lower = prefix.to_ascii_lowercase();
        if !lower.ends_with(".rpf") && !lower.ends_with(".img") {
            continue;
        }
        let is_file = |root: &Path| vfs::find_case_insensitive(root, &prefix).is_some_and(|p| p.is_file());
        if is_file(game_dir) || mods.as_deref().is_some_and(is_file) {
            return Some(Target { archive: prefix, inner: segs[n..].join("/") });
        }
    }
    None
}

/// One change inside an archive.
#[derive(Debug, Clone)]
pub enum Op {
    /// Put this file content at the path (RSC7 files become resources).
    Set(Vec<u8>),
    /// Put this stored entry at the path.
    SetRaw(RawEntry),
    /// Remove the file or folder.
    Remove,
    /// Rename/move to this path (inside the same archive).
    Rename(String),
    /// Create an empty folder.
    CreateDir,
}

#[derive(Debug, Clone)]
pub struct Applied {
    /// The archive in the mods folder that was changed.
    pub path: PathBuf,
    /// True if the archive was copied into the mods folder first.
    pub created: bool,
    pub stats: CommitStats,
}

pub(crate) fn mods_dir_or_create(game_dir: &Path) -> Result<PathBuf> {
    match rage_mods::mods_dir(game_dir) {
        Some(m) => Ok(m),
        None => {
            let m = game_dir.join(rage_mods::overlay::folder_name(game_dir));
            fs::create_dir_all(&m).with_context(|| format!("creating {}", m.display()))?;
            Ok(m)
        }
    }
}

/// Makes sure `archive` exists in the mods folder (copying it from the game
/// once). Returns its path and whether it was just created.
fn ensure_in_mods(game_dir: &Path, mods: &Path, archive: &str, journal: &Journal) -> Result<(PathBuf, String, bool)> {
    if let Some(p) = vfs::find_case_insensitive(mods, archive).filter(|p| p.is_file()) {
        let rel = p.strip_prefix(mods).unwrap_or(Path::new(archive)).to_string_lossy().replace('\\', "/");
        return Ok((p, rel, false));
    }
    let source = vfs::find_case_insensitive(game_dir, archive)
        .filter(|p| p.is_file())
        .with_context(|| format!("{archive} not found in the game folder"))?;
    // Keep the game's casing so the mod loader finds the copy.
    let rel = source.strip_prefix(game_dir).unwrap_or(Path::new(archive)).to_string_lossy().replace('\\', "/");
    let dest = mods.join(&rel);
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = partial_copy(&dest);
    // `fs::copy` uses copy_file_range on Linux, which reflinks on btrfs/XFS.
    fs::copy(&source, &tmp).with_context(|| format!("copying {} into the mods folder", source.display()))?;
    // `fs::copy` keeps the read-only flag, and the game's files may carry it: the copy must be editable.
    make_writable(&tmp).with_context(|| format!("making the copy of {} writable", source.display()))?;
    fs::rename(&tmp, &dest)?;
    journal.record_created(
        &rel,
        &format!(
            "Copied {rel} into the {} folder",
            mods.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        ),
    )?;
    Ok((dest, rel, true))
}

/// Applies `ops` (paths inside `archive`) to the archive's copy in the mods folder.
pub fn apply(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
) -> Result<Applied> {
    apply_grouped(game_dir, keys, archive, ops, description, None)
}

/// Like [`apply`], but at the destination given instead of the one chosen for the game: with
/// [`Dest::Game`] the game's own archive is changed in place (any game).
pub fn apply_to(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    dest: Dest,
) -> Result<Applied> {
    let mods = mods_dir_or_create(game_dir)?;
    apply_on(game_dir, keys, archive, ops, description, &Journal::new(&mods), dest)
}

/// Like [`apply`], recording in `journal` (the mods folder's, e.g. one step of several changes).
pub fn apply_in(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    journal: &Journal,
) -> Result<Applied> {
    mods_dir_or_create(game_dir)?;
    apply_on(game_dir, keys, archive, ops, description, journal, Dest::chosen(game_dir))
}

/// Like [`apply`], recording the journal entries under `group` (e.g. a package).
pub fn apply_grouped(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    group: Option<&str>,
) -> Result<Applied> {
    let mods = mods_dir_or_create(game_dir)?;
    let journal = Journal::new(&mods).grouped(group);
    apply_on(game_dir, keys, archive, ops, description, &journal, Dest::chosen(game_dir))
}

/// Applies `ops` to `archive` at `dest`, by the archive's kind.
fn apply_on(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    journal: &Journal,
    dest: Dest,
) -> Result<Applied> {
    let mods = &mods_dir_or_create(game_dir)?;
    if rage_mods::overlay::is_rdr2(game_dir) {
        return apply_rdr2(game_dir, mods, archive, ops, description, (journal, dest));
    }
    if archive.to_ascii_lowercase().ends_with(".img") {
        return apply_img(game_dir, mods, archive, ops, description, (journal, dest));
    }
    let gta4 = vfs::find_case_insensitive(game_dir, archive).is_some_and(|p| rage_rpf::Gta4Archive::file_is_gta4(&p));
    if gta4 {
        return apply_gta4_rpf(game_dir, mods, archive, ops, description, (journal, dest));
    }
    let (path, rel, created) = place(game_dir, mods, archive, (journal, dest))?;
    let mut editor = ArchiveEditor::open(&path, keys.clone())?;
    let temp_root = mods.join(".openrage").join("tmp");
    apply_ops(&mut editor, ops, &keys, &temp_root)?;
    let io = |e: anyhow::Error| rage_rpf::RpfError::Io(std::io::Error::other(e.to_string()));
    let stats = editor.commit(&mut |backup| record(journal, dest, &rel, description, backup).map_err(io))?;
    Ok(Applied { path, created, stats })
}

/// Applies `ops` to an RDR2 archive: through `lml/replace`, or in the game's archive itself.
fn apply_rdr2(
    game_dir: &Path,
    mods: &Path,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    (journal, dest): (&Journal, Dest),
) -> Result<Applied> {
    match dest {
        Dest::Overlay => crate::rdr2_install::apply(game_dir, mods, archive, ops, description, journal),
        Dest::Game { keep_original } => {
            let (path, rel) = prepare_game_file(game_dir, mods, archive, keep_original)?;
            crate::rdr2_install::apply_in_game(mods, (&path, &rel), ops, description, journal)
        }
    }
}

/// The file a change at `dest` is written to: the game's own (original kept first, if asked), or the
/// archive's copy in the overlay folder (made on the first change). With its path as journaled and
/// whether the copy was made now.
fn place(
    game_dir: &Path,
    mods: &Path,
    archive: &str,
    (journal, dest): (&Journal, Dest),
) -> Result<(PathBuf, String, bool)> {
    match dest {
        Dest::Game { keep_original } => {
            let (path, rel) = prepare_game_file(game_dir, mods, archive, keep_original)?;
            Ok((path, rel, false))
        }
        Dest::Overlay => ensure_in_mods(game_dir, mods, archive, journal),
    }
}

/// Records one commit for undo, as a change of the game's file or of the overlay folder's.
fn record(journal: &Journal, dest: Dest, rel: &str, description: &str, backup: &rage_rpf::Backup) -> Result<()> {
    match dest {
        Dest::Game { .. } => journal.record_game_edit(rel, description, backup).map(|_| ()),
        Dest::Overlay => journal.record_edit(rel, description, backup).map(|_| ()),
    }
}

/// Applies `ops` to a GTA IV image archive (`.img`), copied once into the
/// overlay folder (`update`). Image archives have no folders: every path is
/// an entry name.
fn apply_img(
    game_dir: &Path,
    mods: &Path,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    to: (&Journal, Dest),
) -> Result<Applied> {
    use rage_rpf::gta4_editor::{ImgEdit, commit_img_with};
    let flat = |p: &str| -> Result<String> {
        let p = p.trim_matches('/');
        if p.is_empty() || p.contains('/') {
            bail!("{p}: image archives have no folders");
        }
        Ok(p.to_owned())
    };
    let edits: Vec<ImgEdit> = ops
        .iter()
        .map(|(path, op)| {
            Ok(match op {
                Op::Set(data) => ImgEdit::Set { name: flat(path)?, data: data.clone() },
                Op::Remove => ImgEdit::Remove { name: flat(path)? },
                Op::Rename(to) => ImgEdit::Rename { from: flat(path)?, to: flat(to)? },
                Op::SetRaw(_) => bail!("{path}: stored GTA V entries cannot go into a GTA IV archive"),
                Op::CreateDir => bail!("{path}: image archives have no folders"),
            })
        })
        .collect::<Result<_>>()?;
    let key = rage_rpf::gta4::default_key();
    commit_gta4(game_dir, mods, archive, description, to, &mut |path, before| {
        commit_img_with(path, key.as_deref(), &edits, before)
    })
}

/// Applies `ops` to a GTA IV package (`.rpf`, RPF2 or RPF3), like [`apply_img`].
fn apply_gta4_rpf(
    game_dir: &Path,
    mods: &Path,
    archive: &str,
    ops: &[(String, Op)],
    description: &str,
    to: (&Journal, Dest),
) -> Result<Applied> {
    use rage_rpf::gta4_rpf_editor::{RpfEdit, commit_rpf_with};
    let clean = |p: &str| p.trim_matches('/').to_owned();
    let edits: Vec<RpfEdit> = ops
        .iter()
        .map(|(path, op)| {
            Ok(match op {
                Op::Set(data) => RpfEdit::Set { path: clean(path), data: data.clone() },
                Op::Remove => RpfEdit::Remove { path: clean(path) },
                Op::Rename(to) => RpfEdit::Rename { from: clean(path), to: clean(to) },
                Op::CreateDir => RpfEdit::CreateDir { path: clean(path) },
                Op::SetRaw(_) => bail!("{path}: stored GTA V entries cannot go into a GTA IV archive"),
            })
        })
        .collect::<Result<_>>()?;
    let key = rage_rpf::gta4::default_key();
    let applied = commit_gta4(game_dir, mods, archive, description, to, &mut |path, before| {
        commit_rpf_with(path, key.as_deref(), &edits, before)
    })?;
    // Audio packages store only hashes: keep the names of new entries.
    let mut magic = [0u8; 4];
    let rpf3 = std::fs::File::open(&applied.path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic))
        .is_ok_and(|_| &magic == b"RPF3");
    if rpf3 {
        let names: Vec<String> = edits
            .iter()
            .filter_map(|e| match e {
                RpfEdit::Set { path, .. } | RpfEdit::CreateDir { path } => Some(path.as_str()),
                RpfEdit::Rename { to, .. } => Some(to.as_str()),
                RpfEdit::Remove { .. } => None,
            })
            .flat_map(|p| p.split('/'))
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect();
        crate::gta4::remember_audio_names(game_dir, &names)?;
    }
    Ok(applied)
}

type Commit<'a> = dyn FnMut(
        &Path,
        &mut dyn FnMut(&rage_rpf::Backup) -> Result<(), rage_rpf::RpfError>,
    ) -> Result<CommitStats, rage_rpf::RpfError>
    + 'a;

/// Runs a GTA IV archive commit on the chosen target: the archive's copy in
/// the overlay folder (made on the first change), or the game's own file
/// (original kept). Every commit is recorded for undo.
fn commit_gta4(
    game_dir: &Path,
    mods: &Path,
    archive: &str,
    description: &str,
    (journal, dest): (&Journal, Dest),
    commit: &mut Commit,
) -> Result<Applied> {
    let io = |e: anyhow::Error| rage_rpf::RpfError::Io(std::io::Error::other(e.to_string()));
    let (path, rel, created) = place(game_dir, mods, archive, (journal, dest))?;
    let stats = commit(&path, &mut |backup| record(journal, dest, &rel, description, backup).map_err(io))?;
    Ok(Applied { path, created, stats })
}

/// Where one change goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dest {
    /// The overlay folder.
    Overlay,
    /// The game's own file, changed in place; `keep_original` copies it once first.
    Game { keep_original: bool },
}

impl Dest {
    /// The destination chosen for a game in the settings ([`write_target`], `keep_originals`).
    pub fn chosen(game_dir: &Path) -> Self {
        match write_target(game_dir) {
            WriteTarget::Overlay => Self::Overlay,
            WriteTarget::Game => Self::Game { keep_original: keeps_originals() },
        }
    }
}

/// Whether a game file is copied once before it is changed in place (`settings.conf`: `keep_originals=`).
pub fn keeps_originals() -> bool {
    crate::config::Config::load().keep_originals.unwrap_or(true)
}

/// Where changes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteTarget {
    /// The overlay folder (`mods`, GTA IV: `update`); the game folder stays untouched.
    Overlay,
    /// The game's own files, when chosen. The original of every changed file is kept first in
    /// `<overlay>/.openrage/originals/<same path>` (unless `keep_originals` is off).
    Game,
}

/// Whether a game's own files may be changed in place: not for GTA VI, whose archives are read-only.
pub fn can_write_in_game(game_dir: &Path) -> bool {
    Game::detect(game_dir) != Detection::Found(Game::Gta6)
}

fn same_game(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let p = crate::gta4::normalize_dir(p);
        p.canonicalize().unwrap_or(p)
    };
    norm(a) == norm(b)
}

/// The write target chosen for a game (`settings.conf`: `write_in_game=`); the overlay folder unless chosen.
pub fn write_target(game_dir: &Path) -> WriteTarget {
    if !can_write_in_game(game_dir) {
        return WriteTarget::Overlay;
    }
    let cfg = crate::config::Config::load();
    if cfg.write_in_game.iter().any(|g| same_game(g, game_dir)) { WriteTarget::Game } else { WriteTarget::Overlay }
}

/// Chooses the write target for a game and saves it.
pub fn set_write_target(game_dir: &Path, target: WriteTarget) -> Result<()> {
    if target == WriteTarget::Game && !can_write_in_game(game_dir) {
        bail!("GTA VI archives are read-only: changes cannot be written into its game folder");
    }
    let mut cfg = crate::config::Config::load();
    cfg.write_in_game.retain(|g| !same_game(g, game_dir));
    if target == WriteTarget::Game {
        cfg.write_in_game.push(game_dir.to_owned());
    }
    cfg.save()
}

/// Clears the read-only flag of a file we made (a copy of a game file), so that it can be edited.
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut perm = fs::metadata(path)?.permissions();
    if !perm.readonly() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perm.set_mode(perm.mode() | 0o200);
    }
    #[cfg(not(unix))]
    perm.set_readonly(false);
    fs::set_permissions(path, perm)
}

/// The file a copy into the overlay folder is written to until it is complete.
fn partial_copy(dest: &Path) -> PathBuf {
    dest.with_extension("rpf.openrage-tmp")
}

/// The file a kept original is written to until it is complete.
fn partial_original(dest: &Path) -> PathBuf {
    dest.with_extension("openrage-tmp")
}

/// A whole game file copied before its first change: into the overlay folder, or as the kept original before it
/// is changed in place. Copying a large archive takes a while; the window says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstCopy {
    /// The file's path relative to the game folder (`update/update.rpf`).
    pub rel: String,
    /// Its size in bytes.
    pub size: u64,
    /// The file being written while it copies: how large it is tells how far the copy is.
    pub partial: PathBuf,
    /// Into the overlay folder (true), or the original kept before the game's file is changed (false).
    pub to_overlay: bool,
}

/// The copy the first change to `archive` (relative to the game folder) at `dest` makes, if it makes one.
pub fn first_copy(game_dir: &Path, archive: &str, dest: Dest) -> Option<FirstCopy> {
    let source = vfs::find_case_insensitive(game_dir, archive).filter(|p| p.is_file())?;
    let rel = source.strip_prefix(game_dir).ok()?.to_string_lossy().replace('\\', "/");
    let mods =
        rage_mods::mods_dir(game_dir).unwrap_or_else(|| game_dir.join(rage_mods::overlay::folder_name(game_dir)));
    let partial = copy_target(game_dir, &mods, &rel, dest)?;
    let size = source.metadata().ok()?.len();
    Some(FirstCopy { rel, size, partial, to_overlay: dest == Dest::Overlay })
}

/// The file the first change to `rel` writes while it copies, if it copies.
fn copy_target(game_dir: &Path, mods: &Path, rel: &str, dest: Dest) -> Option<PathBuf> {
    let in_mods = vfs::find_case_insensitive(mods, rel).is_some_and(|p| p.is_file());
    match dest {
        // RDR2's lml/replace takes single files, never a whole archive.
        Dest::Overlay if in_mods || rage_mods::overlay::is_rdr2(game_dir) => None,
        Dest::Overlay => Some(partial_copy(&mods.join(rel))),
        Dest::Game { keep_original: true } if !in_mods => {
            let kept = originals_dir(mods).join(rel);
            (!kept.is_file()).then(|| partial_original(&kept))
        }
        Dest::Game { .. } => None,
    }
}

fn originals_dir(mods: &Path) -> PathBuf {
    mods.join(rage_mods::overlay::OPENRAGE_FOLDER).join(rage_mods::overlay::ORIGINALS_FOLDER)
}

/// Before a game file is changed in place: refuses if the overlay folder
/// holds a copy (the game would load that one, not the change), and keeps the
/// original once if `keep`. Returns the file and its path relative to the game folder.
fn prepare_game_file(game_dir: &Path, mods: &Path, rel: &str, keep: bool) -> Result<(PathBuf, String)> {
    let folder = rage_mods::overlay::folder_name(game_dir);
    if vfs::find_case_insensitive(mods, rel).is_some_and(|p| p.is_file()) {
        bail!(
            "{folder}/{rel} replaces this file in the game: change that copy (write into the {folder} folder) or \
             remove it first"
        );
    }
    let path = vfs::find_case_insensitive(game_dir, rel)
        .filter(|p| p.is_file())
        .with_context(|| format!("{rel} not found in the game folder"))?;
    let rel = path.strip_prefix(game_dir).unwrap_or(Path::new(rel)).to_string_lossy().replace('\\', "/");
    if keep {
        keep_original(mods, &path, &rel)?;
    }
    Ok((path, rel))
}

/// Copies a game file into the originals folder unless it is there already.
fn keep_original(mods: &Path, path: &Path, rel: &str) -> Result<()> {
    let dest = originals_dir(mods).join(rel);
    if dest.is_file() {
        return Ok(());
    }
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = partial_original(&dest);
    fs::copy(path, &tmp).with_context(|| format!("keeping the original of {rel}"))?;
    fs::rename(&tmp, &dest)?;
    Ok(())
}

/// Game files changed in place whose originals are kept (paths relative to
/// the game folder).
pub fn originals(game_dir: &Path) -> Result<Vec<String>> {
    let Some(mods) = rage_mods::mods_dir(game_dir) else { return Ok(Vec::new()) };
    let root = originals_dir(&mods);
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_none_or(|x| x != "openrage-tmp") {
                out.push(p.strip_prefix(&root).unwrap_or(&p).to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Whether the game's file differs from its kept original (reads both).
pub fn differs_from_original(game_dir: &Path, rel: &str) -> bool {
    let Some(mods) = rage_mods::mods_dir(game_dir) else { return false };
    !same_content(&originals_dir(&mods).join(rel), &game_dir.join(rel))
}

fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(fa), Ok(fb)) = (fs::File::open(a), fs::File::open(b)) else { return false };
    if fa.metadata().map(|m| m.len()).ok() != fb.metadata().map(|m| m.len()).ok() {
        return false;
    }
    let (mut ra, mut rb) = (std::io::BufReader::new(fa), std::io::BufReader::new(fb));
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = match ra.read(&mut ba) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return rb.read(&mut bb[..1]).is_ok_and(|m| m == 0);
        }
        if rb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

/// Puts the kept original of a game file back and forgets the changes made
/// to it (they can no longer be undone one by one). Returns the restored path.
pub fn restore_original(game_dir: &Path, rel: &str) -> Result<PathBuf> {
    let mods = rage_mods::mods_dir(game_dir).context("no originals are kept for this game")?;
    let root = originals_dir(&mods);
    let rel = rel.trim_start_matches('/');
    let src = vfs::find_case_insensitive(&root, rel)
        .filter(|p| p.is_file())
        .with_context(|| format!("no original of {rel} is kept"))?;
    let rel = src.strip_prefix(&root).unwrap_or(Path::new(rel)).to_string_lossy().replace('\\', "/");
    let dest = game_dir.join(&rel);
    let tmp = dest.with_extension("openrage-tmp");
    fs::copy(&src, &tmp).with_context(|| format!("restoring {rel}"))?;
    fs::rename(&tmp, &dest).with_context(|| format!("restoring {rel}"))?;
    Journal::new(&mods).forget_game_file(&rel)?;
    fs::remove_file(&src)?;
    Ok(dest)
}

/// Applies one change to a virtual path (e.g. `x64e.rpf/levels/…/adder.ytd`).
pub fn apply_at(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    vpath: &str,
    op: Op,
    description: &str,
) -> Result<Applied> {
    let Some(target) = split(game_dir, vpath) else { bail!("{vpath} is not inside an archive") };
    apply(game_dir, keys, &target.archive, &[(target.inner, op)], description)
}

/// Writes a loose file (not inside an archive) into the overlay folder
/// (`mods`, GTA IV: `update`) at the same path, so the game loads it instead
/// of its own; recorded for undo. Returns the written file.
pub fn put_loose(game_dir: &Path, vpath: &str, data: &[u8], description: &str) -> Result<PathBuf> {
    put_loose_grouped(game_dir, vpath, data, description, None)
}

/// Like [`put_loose`], recording the journal entry under `group` (e.g. a package).
pub fn put_loose_grouped(
    game_dir: &Path,
    vpath: &str,
    data: &[u8],
    description: &str,
    group: Option<&str>,
) -> Result<PathBuf> {
    if rage_mods::overlay::is_rdr2(game_dir) {
        bail!("{vpath}: for RDR2 only files inside the game's archives can be replaced (through lml/replace)");
    }
    let mods = mods_dir_or_create(game_dir)?;
    let folder = rage_mods::overlay::folder_name(game_dir);
    let rel = vpath.trim_start_matches('/');
    let rel = rel.strip_prefix(&format!("{folder}/")).unwrap_or(rel);
    let safe = vfs::safe_relative_path(rel).with_context(|| format!("{vpath}: not a valid path"))?;
    // Keep the game's casing when the file replaces one of the game's.
    let rel = vfs::find_case_insensitive(game_dir, rel)
        .and_then(|p| p.strip_prefix(game_dir).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
        .unwrap_or_else(|| safe.to_string_lossy().replace('\\', "/"));
    if write_target(game_dir) == WriteTarget::Game {
        if vfs::find_case_insensitive(game_dir, &rel).is_some_and(|p| p.is_file()) {
            prepare_game_file(game_dir, &mods, &rel, keeps_originals())?;
        } else if vfs::find_case_insensitive(&mods, &rel).is_some_and(|p| p.is_file()) {
            bail!("{folder}/{rel} would replace the new file in the game: change that copy or remove it first");
        }
        return Journal::new(&mods).grouped(group).write_file(true, &rel, data, description);
    }
    Journal::new(&mods).grouped(group).write_file(false, &rel, data, description)
}

/// Removes a loose file from the overlay folder (the game's own file is used
/// again); recorded for undo.
pub fn remove_loose(game_dir: &Path, vpath: &str, description: &str) -> Result<()> {
    let mods = rage_mods::mods_dir(game_dir).context("there is no overlay folder")?;
    let folder = rage_mods::overlay::folder_name(game_dir);
    let rel = vpath.trim_start_matches('/');
    let rel = rel.strip_prefix(&format!("{folder}/")).unwrap_or(rel);
    if vfs::find_case_insensitive(&mods, rel).is_none_or(|p| !p.is_file()) {
        bail!("{vpath} is not in the {folder} folder; game files themselves are never deleted");
    }
    Journal::new(&mods).delete_file(rel, description)
}

/// Creates a new, empty top-level archive in the mods folder (e.g. a new DLC pack).
pub fn create_archive(game_dir: &Path, archive: &str, description: &str, group: Option<&str>) -> Result<PathBuf> {
    if rage_mods::overlay::is_rdr2(game_dir) {
        bail!("{archive}: new top-level archives are not loaded for RDR2");
    }
    let mods = mods_dir_or_create(game_dir)?;
    let safe = vfs::safe_relative_path(archive).with_context(|| format!("{archive}: not a valid path"))?;
    let dest = mods.join(safe);
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&dest, rage_rpf::ArchiveWriter::new().build()?)?;
    Journal::new(&mods).grouped(group).record_created(archive, description)?;
    Ok(dest)
}

/// Undoes the newest change in the mods folder.
pub fn undo_last(game_dir: &Path) -> Result<Option<crate::journal::Entry>> {
    let Some(mods) = rage_mods::mods_dir(game_dir) else { return Ok(None) };
    Journal::new(&mods).undo_last()
}
