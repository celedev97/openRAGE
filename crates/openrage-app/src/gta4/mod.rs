//! GTA IV: key setup from the user's own `GTAIV.exe`, game detection and extraction.

pub mod cutscene;
pub mod effects;
mod field;
pub mod sounds;
mod text;

pub use field::Field;
pub use text::TextForm;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use rage_crypto::Gta4Key;
use rage_rpf::{Gta4Archive, Gta4EntryId, vfs};

use crate::extract::ExtractSummary;

/// The game executable, which holds the archive key.
pub const EXECUTABLE: &str = rage_core::game::GTA4_EXE;

/// An encrypted archive every GTA IV installation has, used to check the key.
const PROOF_ARCHIVE: &str = "pc/models/cdimages/vehicles.img";

/// Whether `dir` is a GTA IV game folder (the one holding `GTAIV.exe`).
#[allow(clippy::disallowed_methods)] // reads the programs of one folder: see clippy.toml
fn is_gta4_dir(dir: &Path) -> bool {
    rage_core::game::Game::programs(dir).contains(&rage_core::game::Game::Gta4)
}

/// The Steam folder `Grand Theft Auto IV` keeps the game in its `GTAIV`
/// subfolder: return that subfolder when `dir` is the outer one.
pub fn normalize_dir(dir: &Path) -> PathBuf {
    let inner = dir.join("GTAIV");
    if !is_gta4_dir(dir) && is_gta4_dir(&inner) { inner } else { dir.to_owned() }
}

/// Outcome of a key setup.
#[derive(Debug)]
pub struct Gta4Setup {
    pub exe: PathBuf,
    pub scan_seconds: f32,
    /// Entries of the archive that was decrypted to prove the key works.
    pub verified_entries: Option<usize>,
    pub cache_path: PathBuf,
}

/// Finds the archive key in the game's executable, checks it on one of the
/// game's archives and caches it in the config folder.
pub fn derive_key(game_dir: &Path) -> Result<(Arc<Gta4Key>, Gta4Setup)> {
    let exe = game_dir.join(EXECUTABLE);
    if !exe.is_file() {
        bail!("{} does not contain {EXECUTABLE}", game_dir.display());
    }
    let started = Instant::now();
    let data = fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?;
    let key = Gta4Key::find_in_executable(&data)
        .with_context(|| format!("the archive key was not found in {}", exe.display()))?;
    let scan_seconds = started.elapsed().as_secs_f32();
    let key = Arc::new(key);
    let verified_entries = match vfs::find_case_insensitive(game_dir, PROOF_ARCHIVE) {
        Some(p) => Some(Gta4Archive::open(&p, Some(key.clone()))?.len() - 1),
        None => None,
    };
    let cache_path = crate::paths::gta4_keys().context("no per-user config directory available")?;
    key.save(&cache_path)?;
    Ok((key, Gta4Setup { exe, scan_seconds, verified_entries, cache_path }))
}

/// Makes the key available to archives opened through the virtual file
/// system: from the cache, or found in `GTAIV.exe` and cached the first time.
pub fn register(game_dir: &Path) -> Result<Arc<Gta4Key>> {
    let cached = crate::paths::gta4_keys().filter(|p| p.is_file()).and_then(|p| Gta4Key::load(&p).ok());
    let key = match cached {
        Some(k) => Arc::new(k),
        None => derive_key(game_dir)?.0,
    };
    rage_rpf::gta4::set_default_key(Some(key.clone()));
    rage_rpf::gta4::set_audio_names(Some(Arc::new(audio_names(game_dir))));
    Ok(key)
}

/// Folders with the audio configuration (main game and episodes; the
/// `update` folder's copies as well).
const AUDIO_CONFIG: [&str; 3] = ["pc/audio/config", "TLAD/pc/audio/config", "TBoGT/pc/audio/config"];

/// Names for the hashes of the audio packages (RPF3), taken from the game's
/// own audio configuration: its banks are named there as `FOLDER\BANK`.
/// Names are lower case; hashes are joaat of the name.
pub fn audio_names(game_dir: &Path) -> rage_rpf::gta4::AudioNames {
    let mut names = rage_rpf::gta4::AudioNames::new();
    // Names of entries created with OpenRAGE.
    if let Some(file) = own_audio_names_file(game_dir)
        && let Ok(text) = fs::read_to_string(file)
    {
        for n in text.lines().map(str::trim).filter(|n| !n.is_empty()) {
            names.entry(rage_core::hash::joaat(n)).or_insert_with(|| n.to_ascii_lowercase());
        }
    }
    let roots = [game_dir.to_owned(), game_dir.join(rage_mods::overlay::UPDATE_FOLDER)];
    for root in &roots {
        for dir in AUDIO_CONFIG {
            let Some(dir) = rage_rpf::vfs::find_case_insensitive(root, dir) else { continue };
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for file in rd.flatten() {
                let Ok(data) = fs::read(file.path()) else { continue };
                add_audio_names(&data, &mut names);
            }
        }
    }
    names
}

/// Where names of audio entries created with OpenRAGE are kept:
/// `<update>/.openrage/audio-names.txt`, one per line.
fn own_audio_names_file(game_dir: &Path) -> Option<PathBuf> {
    let overlay = rage_mods::mods_dir(game_dir)?;
    Some(overlay.join(rage_mods::overlay::OPENRAGE_FOLDER).join("audio-names.txt"))
}

/// Remembers the names of audio entries the user created (names that are
/// not just a hash), so they show by name from now on.
pub fn remember_audio_names(game_dir: &Path, names: &[String]) -> Result<()> {
    let names: Vec<String> = names
        .iter()
        .filter(|n| !(n.len() == 8 && u32::from_str_radix(n, 16).is_ok()))
        .map(|n| n.to_ascii_lowercase())
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    rage_rpf::gta4::add_audio_names(&names);
    let Some(file) = own_audio_names_file(game_dir) else { return Ok(()) };
    let known = fs::read_to_string(&file).unwrap_or_default();
    let new: Vec<&String> = names.iter().filter(|n| !known.lines().any(|k| k.trim() == n.as_str())).collect();
    if new.is_empty() {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut text = known;
    for n in new {
        text.push_str(n);
        text.push('\n');
    }
    fs::write(&file, text).with_context(|| format!("writing {}", file.display()))
}

/// Adds every word of `data` (letters, digits, `_`, `-`, `.`; split at `\`
/// and `/`) as a name.
fn add_audio_names(data: &[u8], names: &mut rage_rpf::gta4::AudioNames) {
    let word = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    for run in data.split(|b| !word(b)) {
        if run.len() >= 2 && run.len() <= 64 {
            let name = String::from_utf8_lossy(run).to_ascii_lowercase();
            names.entry(rage_core::hash::joaat(&name)).or_insert(name);
        }
    }
}

/// Writes one archive entry (`(id, relative path)`) below `out` and reports progress.
fn write_entry(
    archive: &Gta4Archive,
    out: &Path,
    (id, rel): (Gta4EntryId, &str),
    s: &mut ExtractSummary,
    progress: &mut dyn FnMut(&ExtractSummary, &str),
) -> Result<()> {
    let target = out.join(vfs::safe_relative_path(rel).with_context(|| format!("unsafe path {rel}"))?);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    match archive.read(id) {
        Ok(data) => {
            fs::write(&target, &data)?;
            s.files += 1;
            s.bytes += data.len() as u64;
        }
        Err(e) => s.failures.push(e.to_string()),
    }
    progress(s, rel);
    Ok(())
}

/// Extracts an entry of a GTA IV archive (a file, a folder or the whole
/// archive) below `out`. Files keep their stored form: resources stay RSC5
/// files, the form OpenIV exports.
pub fn extract(
    archive: &Gta4Archive,
    id: Gta4EntryId,
    out: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&ExtractSummary, &str),
) -> Result<ExtractSummary> {
    let mut summary = ExtractSummary { target: out.to_path_buf(), ..Default::default() };
    let entry = archive.entry(id);
    if !entry.is_dir() {
        write_entry(archive, out, (id, &entry.name), &mut summary, progress)?;
        summary.target = out.join(&entry.name);
        return Ok(summary);
    }
    // The archive itself extracts into a folder named after it.
    let base = if id == Gta4Archive::ROOT { archive.display_name().to_owned() } else { entry.name.clone() };
    summary.target = out.join(&base);
    let mut files = Vec::new();
    vfs::walk_gta4(archive, id, &base, &mut |i, p| {
        if !archive.entry(i).is_dir() {
            files.push((i, p.to_owned()));
        }
    });
    for (i, rel) in files {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        write_entry(archive, out, (i, &rel), &mut summary, progress)?;
    }
    Ok(summary)
}

/// Short type label of an entry for listings: `dir`, `resource` or `file`.
pub fn kind_label(archive: &Gta4Archive, id: Gta4EntryId) -> &'static str {
    let e = archive.entry(id);
    if e.is_dir() {
        "dir"
    } else if e.resource_type().is_some() {
        "resource"
    } else {
        "file"
    }
}

/// What a resource type number stands for.
pub fn resource_type_name(t: u32) -> &'static str {
    match t {
        1 => "generic",
        7 | 8 => "texture dictionary",
        32 => "bounds",
        110 => "drawable",
        112 => "fragment",
        _ => "resource",
    }
}

// ---------------------------------------------------------------------------
// Textures for models

/// Where the game's texture dictionaries are and which dictionary a model uses.
#[derive(Default)]
pub struct TextureIndex {
    /// `.wtd` name (lower case, without extension) → archives holding one.
    dictionaries: HashMap<String, Vec<PathBuf>>,
    /// Model name (lower case, without extension) → archives and the entry's name there.
    models: HashMap<String, Vec<(PathBuf, String)>>,
    /// Model name → texture dictionary name (from the `.ide` files), lower case.
    model_txd: HashMap<String, String>,
    /// Texture dictionary → its parent (`txdp` sections), lower case.
    parent: HashMap<String, String>,
    /// Model names by hash (joaat of the lower-case name), as the `.ide` files write them.
    model_names: HashMap<u32, String>,
    /// Models inside drawable dictionaries (`.wdd`): name hash → archive and
    /// dictionary entry. Read on first use (a few seconds).
    members: OnceLock<HashMap<u32, (PathBuf, String)>>,
    /// Interiors (`mlo` sections): name hash → the objects inside.
    mlos: HashMap<u32, Vec<MloEntity>>,
    /// How far away objects are drawn (`objs`, `tobj`): name hash → metres.
    draw_distances: HashMap<u32, f32>,
}

/// In an `mlo` section: the interior being read, and whether its rooms and
/// portals (after its objects) have started.
#[derive(Default)]
struct MloState {
    current: Option<u32>,
    rooms: bool,
}

/// An object inside an interior (`mlo` section of an `.ide`), in the
/// interior's coordinates. The rotation is stored inverted, as in placement files.
#[derive(Debug, Clone, PartialEq)]
pub struct MloEntity {
    pub model: String,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

/// Where a model's drawable is: a file of its own, or one entry of a drawable dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSource {
    /// Virtual path of a `.wdr`, `.wft` or `.wdd`.
    File(String),
    /// Virtual path of a `.wdd` and the model's name hash in it.
    Member { dictionary: String, hash: u32 },
}

/// The section an `.ide` line without fields starts (`cars`), empty for the
/// `end` of one; `None` for a record.
fn ide_section(line: &str) -> Option<String> {
    if line.contains(',') {
        return None;
    }
    Some(if line.eq_ignore_ascii_case("end") { String::new() } else { line.to_ascii_lowercase() })
}

/// The records of the `wanted` sections of an `.ide` file with the name of
/// their section. The game's files leave out some commas, so fields end at
/// white space as well; a record has at least one.
pub fn ide_records<'a>(text: &'a str, wanted: &[&str]) -> Vec<(String, Vec<&'a str>)> {
    let mut out = Vec::new();
    let mut section = String::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(next) = ide_section(line) {
            section = next;
        } else if wanted.contains(&section.as_str()) {
            let row: Vec<&str> = line.split([',', ' ', '\t']).filter(|f| !f.is_empty()).collect();
            if !row.is_empty() {
                out.push((section.clone(), row));
            }
        }
    }
    out
}

impl TextureIndex {
    /// Scans a GTA IV game folder: every `.ide` file and the tables of every `.img`.
    pub fn build(game: &Path) -> Self {
        let mut index = TextureIndex::default();
        let mut files = Vec::new();
        collect_files(game, &mut files);
        files.sort();
        for path in files {
            let ext = path.extension().map(|e| e.to_ascii_lowercase()).unwrap_or_default();
            if ext == "ide" {
                if let Ok(text) = fs::read(&path) {
                    index.add_ide(&String::from_utf8_lossy(&text));
                }
            } else if ext == "img"
                && Gta4Archive::file_is_gta4(&path)
                && let Ok(a) = Gta4Archive::open_default(&path)
            {
                for id in a.children(Gta4Archive::ROOT) {
                    let entry = &a.entry(id).name;
                    let name = entry.to_ascii_lowercase();
                    if let Some(stem) = name.strip_suffix(".wtd") {
                        index.dictionaries.entry(stem.to_owned()).or_default().push(path.clone());
                    } else if let Some((stem, "wdr" | "wft" | "wdd")) = name.rsplit_once('.') {
                        index.models.entry(stem.to_owned()).or_default().push((path.clone(), entry.clone()));
                    }
                }
            }
        }
        index
    }

    /// Reads the model → dictionary lines of an `.ide` file, and its interiors.
    pub fn add_ide(&mut self, text: &str) {
        let mut section = String::new();
        let mut mlo = MloState::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if section == "mlo" && self.mlo_line(line, &mut mlo) {
                continue;
            }
            if let Some(next) = ide_section(line) {
                section = next;
                continue;
            }
            self.ide_model_line(&section, line);
        }
    }

    /// Handles one line of an `mlo` section; `false` when it is neither a
    /// keyword nor a comma-separated record.
    fn mlo_line(&mut self, line: &str, mlo: &mut MloState) -> bool {
        match line.to_ascii_lowercase().as_str() {
            "mloroomstart" | "roomend" | "mloportalstart" => {
                mlo.rooms = true;
                return true;
            }
            "mloend" => {
                *mlo = MloState::default();
                return true;
            }
            _ => {}
        }
        if !line.contains(',') {
            return false;
        }
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        match mlo.current {
            // `Portacabin, 2048, 2, 3, 22, -1, -1, -1`: a new interior.
            None => {
                let hash = rage_core::hash::joaat(f[0]);
                self.model_names.entry(hash).or_insert_with(|| f[0].to_owned());
                self.mlos.entry(hash).or_default().clear();
                mlo.current = Some(hash);
            }
            // `KM_PortacabinDoor, x, y, z, qx, qy, qz, qw, 0, 384,`: an object in it.
            Some(hash) if !mlo.rooms => self.add_mlo_entity(hash, &f),
            Some(_) => {}
        }
        true
    }

    fn add_mlo_entity(&mut self, hash: u32, f: &[&str]) {
        let v: Vec<f32> = f.iter().skip(1).take(7).filter_map(|v| v.parse().ok()).collect();
        if let ([x, y, z, qx, qy, qz, qw], false) = (v.as_slice(), f[0].is_empty()) {
            self.mlos.entry(hash).or_default().push(MloEntity {
                model: f[0].to_owned(),
                position: [*x, *y, *z],
                rotation: [*qx, *qy, *qz, *qw],
            });
        }
    }

    /// Handles one comma-separated record of a model section.
    fn ide_model_line(&mut self, section: &str, line: &str) {
        if matches!(section, "objs" | "tobj" | "anim" | "cars" | "peds" | "weap")
            && let Some(model) = line.split(',').next().map(str::trim).filter(|m| !m.is_empty())
        {
            self.model_names.entry(rage_core::hash::joaat(model)).or_insert_with(|| model.to_owned());
            if matches!(section, "objs" | "tobj")
                && let Some(far) = line.split(',').nth(2).and_then(|d| d.trim().parse::<f32>().ok())
            {
                self.draw_distances.entry(rage_core::hash::joaat(model)).or_insert(far);
            }
        }
        let mut fields = line.split(',').map(|f| f.trim().to_ascii_lowercase());
        let (Some(a), Some(b)) = (fields.next(), fields.next()) else { return };
        if a.is_empty() || b.is_empty() || b == "null" {
            return;
        }
        match section {
            "objs" | "tobj" | "anim" | "cars" => {
                self.model_txd.entry(a).or_insert(b);
            }
            "txdp" => {
                self.parent.entry(a).or_insert(b);
            }
            _ => {}
        }
    }

    /// The objects inside an interior (a model placed like any other).
    pub fn mlo_entities(&self, hash: u32) -> Option<&[MloEntity]> {
        self.mlos.get(&hash).map(Vec::as_slice)
    }

    /// How far away a model is drawn (metres), if an `.ide` file says.
    pub fn draw_distance(&self, hash: u32) -> Option<f32> {
        self.draw_distances.get(&hash).copied()
    }

    /// A model's name from its hash, if an `.ide` file defines it.
    pub fn model_name(&self, hash: u32) -> Option<String> {
        self.model_names.get(&hash).cloned()
    }

    /// The dictionaries a model's textures may come from, most specific first:
    /// its own dictionary from the `.ide` files and that one's parents.
    pub fn dictionaries_for(&self, model: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut next = self.model_txd.get(&model.to_ascii_lowercase()).cloned();
        while let Some(name) = next.take() {
            if out.contains(&name) || out.len() > 16 {
                break;
            }
            next = self.parent.get(&name).cloned();
            out.push(name);
        }
        out
    }

    /// The virtual path (relative to `game`) of a model file, preferring one
    /// below `near` (the placement file's folder or episode).
    pub fn model_path(&self, name: &str, near: &Path, game: &Path) -> Option<String> {
        let found = self.models.get(&name.to_ascii_lowercase())?;
        let rank = |p: &Path| {
            near.ancestors().take_while(|a| a.starts_with(game)).position(|a| p.starts_with(a)).unwrap_or(usize::MAX)
        };
        let (archive, entry) = found.iter().min_by_key(|(p, _)| rank(p))?;
        let rel = archive.strip_prefix(game).ok()?.to_string_lossy().replace('\\', "/");
        Some(format!("{rel}/{entry}"))
    }

    /// Every model file named `name` (any case, without extension): the
    /// archive and the entry's name there.
    pub fn model_files(&self, name: &str) -> &[(PathBuf, String)] {
        self.models.get(&name.to_ascii_lowercase()).map_or(&[], Vec::as_slice)
    }

    /// The models inside the game's drawable dictionaries (peds' excluded),
    /// read once.
    pub fn dictionary_members(&self) -> &HashMap<u32, (PathBuf, String)> {
        use rayon::prelude::*;
        self.members.get_or_init(|| {
            let mut by_archive: HashMap<PathBuf, Vec<String>> = HashMap::new();
            for (path, entry) in self.models.values().flatten() {
                let peds = path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("componentpeds.img"));
                if !peds && entry.to_ascii_lowercase().ends_with(".wdd") {
                    by_archive.entry(path.clone()).or_default().push(entry.clone());
                }
            }
            by_archive
                .into_par_iter()
                .flat_map_iter(|(path, entries)| {
                    let mut found = Vec::new();
                    if let Ok(a) = Gta4Archive::open_default(&path) {
                        for entry in entries {
                            let Some(id) = a.find_child(Gta4Archive::ROOT, &entry) else { continue };
                            let Ok(res) = a.read_resource(id) else { continue };
                            let root = rage_resource::Resource::ROOT;
                            let (Ok(list), Ok(count)) = (res.u32(root + 0x10), res.u16(root + 0x1C)) else { continue };
                            for k in 0..count as u64 {
                                if let Ok(hash) = res.u32(list as u64 + k * 4) {
                                    found.push((hash, (path.clone(), entry.clone())));
                                }
                            }
                        }
                    }
                    found
                })
                .collect()
        })
    }

    /// Where the model `name` is, preferring files below `near`; models
    /// without a file of their own are looked up in the drawable dictionaries.
    pub fn model_source(&self, name: &str, near: &Path, game: &Path) -> Option<ModelSource> {
        if let Some(p) = self.model_path(name, near, game) {
            return Some(ModelSource::File(p));
        }
        let hash = rage_core::hash::joaat(name);
        let (archive, entry) = self.dictionary_members().get(&hash)?;
        let rel = archive.strip_prefix(game).ok()?.to_string_lossy().replace('\\', "/");
        Some(ModelSource::Member { dictionary: format!("{rel}/{entry}"), hash })
    }

    /// Archives that hold `<name>.wtd`, those below `prefer` first (an
    /// episode's own files before the base game's).
    pub fn archives_of(&self, name: &str, prefer: &Path) -> Vec<PathBuf> {
        let mut found = self.dictionaries.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default();
        found.sort_by_key(|p| !p.starts_with(prefer));
        found
    }
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        // OpenRAGE's own data (journal, kept originals) is not part of the game.
        if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(rage_mods::overlay::OPENRAGE_FOLDER)) {
            continue;
        }
        if p.is_dir() {
            collect_files(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ide") || e.eq_ignore_ascii_case("img")) {
            out.push(p);
        }
    }
}

/// The texture index of a game folder, built once.
fn index_cache() -> &'static Mutex<HashMap<PathBuf, Arc<TextureIndex>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<TextureIndex>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Drops the cached index of `game`, so the next use reads the `.ide` files
/// again (after one was edited).
pub fn forget_texture_index(game: &Path) {
    if let Ok(mut c) = index_cache().lock() {
        c.remove(game);
    }
}

pub fn texture_index(game: &Path) -> Arc<TextureIndex> {
    let cache = index_cache();
    if let Some(i) = cache.lock().ok().and_then(|c| c.get(game).cloned()) {
        return i;
    }
    let index = Arc::new(TextureIndex::build(game));
    if let Ok(mut c) = cache.lock() {
        c.insert(game.to_owned(), index.clone());
    }
    index
}

/// Whether a model is a low-detail stand-in (`lod…`, `slod…`).
pub fn is_lod_model(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("lod") || n.starts_with("slod")
}

/// Puts a placement file (`.wpl`, a virtual path) — or a map archive (`.img`)
/// with all of its placement files — together as a scene: every
/// model it places, loaded once with its textures, with all its placements.
/// Low-detail stand-ins are left out unless the file holds nothing else.
pub fn load_map(game: &Path, vpath: &str, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<crate::world::MapScene> {
    // A placement file, or a map archive (`.img`) with all of its placement files.
    let files: Vec<Vec<u8>> = match vfs::resolve(game, vpath, None)? {
        vfs::Node::Gta4File(a, id) => vec![a.read(id)?],
        vfs::Node::PlainFile(p) => vec![fs::read(p)?],
        vfs::Node::Gta4Dir(a, dir) => a
            .children(dir)
            .filter(|&i| a.entry(i).name.to_ascii_lowercase().ends_with(".wpl"))
            .map(|i| a.read(i))
            .collect::<Result<_, _>>()?,
        _ => bail!("{vpath} is neither a placement file nor a map archive"),
    };
    let mut instances = Vec::new();
    for data in &files {
        instances.extend(rage_formats::wpl::parse(data)?.instances);
    }
    if instances.is_empty() {
        bail!("{vpath} places no objects");
    }
    let index = texture_index(game);
    let named = expand_interiors(&index, instances.iter());
    let detailed = named.iter().any(|(n, _)| !is_lod_model(n));
    let named: Vec<(String, rage_formats::math::Mat4)> =
        named.into_iter().filter(|(n, _)| !detailed || !is_lod_model(n)).collect();
    // Models next to the placement file (same folder, then same episode) first.
    let full = game.join(vpath);
    let near = full.ancestors().find(|p| p.is_dir()).map(Path::to_owned).unwrap_or_else(|| game.to_owned());
    load_placed(game, &named, &near, progress)
}

/// Where a placed object stands: placement files store the inverse rotation
/// (as GTA San Andreas and GTA V do).
fn placement(position: [f32; 3], rotation: [f32; 4]) -> rage_formats::math::Mat4 {
    let q = [-rotation[0], -rotation[1], -rotation[2], rotation[3]];
    rage_formats::math::from_trs(position, q, [1.0; 3])
}

/// Placed objects by model name with where they stand; an interior (`mlo`)
/// becomes the objects inside it. Models without a name keep their hash.
fn expand_interiors<'a>(
    index: &TextureIndex,
    instances: impl Iterator<Item = &'a rage_formats::wpl::Instance>,
) -> Vec<(String, rage_formats::math::Mat4)> {
    let mut out = Vec::new();
    for i in instances {
        let at = placement(i.position, i.rotation);
        match index.mlo_entities(i.model_hash) {
            Some(inside) => out.extend(
                inside
                    .iter()
                    .map(|e| (e.model.clone(), rage_formats::math::mul(&at, &placement(e.position, e.rotation)))),
            ),
            None => out.push((index.model_name(i.model_hash).unwrap_or_else(|| format!("0x{:08X}", i.model_hash)), at)),
        }
    }
    out
}

/// Loads the models of placed objects (named), each once with its textures,
/// with all its placements; models below `near` first.
fn load_placed(
    game: &Path,
    named: &[(String, rage_formats::math::Mat4)],
    near: &Path,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<crate::world::MapScene> {
    use rayon::prelude::*;
    let index = texture_index(game);
    let mut by_model: HashMap<String, Vec<rage_formats::math::Mat4>> = HashMap::new();
    for (name, at) in named {
        by_model.entry(name.clone()).or_default().push(*at);
    }
    let objects = by_model.values().map(Vec::len).sum();
    type Placements = Vec<rage_formats::math::Mat4>;
    type Loaded = Vec<(String, crate::models::LoadedModel, Placements)>;
    enum Job {
        /// A model file of its own: name, virtual path, placements.
        File(String, String, Placements),
        /// A drawable dictionary and the (name, hash, placements) wanted from it.
        Dictionary(String, Vec<(String, u32, Placements)>),
    }
    // Models with a file of their own are loaded one by one; those inside a
    // drawable dictionary together with the others from the same dictionary.
    let mut singles: Vec<(String, String, Placements)> = Vec::new();
    let mut dictionaries: HashMap<String, Vec<(String, u32, Placements)>> = HashMap::new();
    let mut missing: Vec<(String, usize)> = Vec::new();
    for (name, transforms) in by_model {
        match index.model_source(&name, near, game) {
            Some(ModelSource::File(vpath)) => singles.push((name, vpath, transforms)),
            Some(ModelSource::Member { dictionary, hash }) => {
                dictionaries.entry(dictionary).or_default().push((name, hash, transforms))
            }
            None => missing.push((name, transforms.len())),
        }
    }
    let jobs: Vec<Job> = singles
        .into_iter()
        .map(|(n, p, t)| Job::File(n, p, t))
        .chain(dictionaries.into_iter().map(|(d, m)| Job::Dictionary(d, m)))
        .collect();
    let (total, done) = (jobs.len(), std::sync::atomic::AtomicUsize::new(0));
    progress(0, total);
    let results: Vec<(Loaded, Vec<(String, usize)>)> = jobs
        .into_par_iter()
        .map(|job| {
            let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(finished, total);
            match job {
                Job::File(name, vpath, transforms) => match crate::models::load(game, None, &vpath) {
                    Ok(m) => (vec![(name, m, transforms)], Vec::new()),
                    Err(_) => (Vec::new(), vec![(name, transforms.len())]),
                },
                Job::Dictionary(dictionary, members) => {
                    let wanted: Vec<(String, u32)> = members.iter().map(|(n, h, _)| (n.clone(), *h)).collect();
                    let mut loaded: HashMap<String, crate::models::LoadedModel> =
                        crate::models::load_gta4_members(game, &dictionary, &wanted)
                            .unwrap_or_default()
                            .into_iter()
                            .collect();
                    let mut ok = Vec::new();
                    let mut lost = Vec::new();
                    for (name, _, transforms) in members {
                        match loaded.remove(&name) {
                            Some(m) => ok.push((name, m, transforms)),
                            None => lost.push((name, transforms.len())),
                        }
                    }
                    (ok, lost)
                }
            }
        })
        .collect();
    let mut models = Vec::new();
    for (ok, lost) in results {
        models.extend(ok);
        missing.extend(lost);
    }
    missing.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(crate::world::MapScene { models, objects, missing })
}

/// The texts of `common/data/carcols.dat`: the base game's, then the
/// episode's own, which adds to it.
pub fn carcols(game: &Path, episode: &str) -> Vec<String> {
    let mut from = vec![""];
    if !episode.is_empty() {
        from.push(episode);
    }
    from.iter()
        .filter_map(|e| vfs::find_case_insensitive(game, &format!("{e}common/data/carcols.dat")))
        .filter_map(|p| fs::read(p).ok())
        .map(|data| String::from_utf8_lossy(&data).into_owned())
        .collect()
}

/// GTA IV's vehicle colours (the `col` sections of `carcols.dat`): RGB from 0
/// to 1, by number. An episode's colours are numbered after the base game's.
pub fn car_colours(game: &Path, episode: &str) -> Vec<[f32; 3]> {
    carcols(game, episode).iter().flat_map(|text| parse_car_colours(text)).collect()
}

fn parse_car_colours(text: &str) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    let mut in_col = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        match line {
            "col" => in_col = true,
            "end" => in_col = false,
            _ if in_col && !line.is_empty() => {
                let rgb: Vec<f32> = line.split(',').take(3).filter_map(|v| v.trim().parse::<f32>().ok()).collect();
                if let [r, g, b] = rgb.as_slice() {
                    out.push([r / 255.0, g / 255.0, b / 255.0]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Every object the map files of an episode (`""` the base game, `TLAD/`,
/// `TBoGT/`; each has a whole copy of the map) place: the placement files
/// inside the map archives (`pc/data/maps/…/*.img`) and next to them. Read
/// once per game and episode.
pub fn map_placements(game: &Path, episode: &str) -> Arc<Vec<rage_formats::wpl::Instance>> {
    type Cache = Mutex<HashMap<(PathBuf, String), Arc<Vec<rage_formats::wpl::Instance>>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let key = (game.to_owned(), episode.to_ascii_lowercase());
    if let Some(found) = CACHE.get_or_init(Default::default).lock().ok().and_then(|c| c.get(&key).cloned()) {
        return found;
    }
    use rayon::prelude::*;
    let mut files = Vec::new();
    if let Some(maps) = vfs::find_case_insensitive(game, &format!("{episode}pc/data/maps")) {
        collect_placement_files(&maps, &mut files);
    }
    files.sort();
    let all: Vec<rage_formats::wpl::Instance> = files
        .par_iter()
        .flat_map_iter(|path| {
            let mut out = Vec::new();
            let is_img = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("img"));
            let datas: Vec<Vec<u8>> = if is_img {
                Gta4Archive::open_default(path)
                    .map(|a| {
                        a.children(Gta4Archive::ROOT)
                            .filter(|&i| a.entry(i).name.to_ascii_lowercase().ends_with(".wpl"))
                            .filter_map(|i| a.read(i).ok())
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                fs::read(path).map(|d| vec![d]).unwrap_or_default()
            };
            for data in datas {
                if let Ok(wpl) = rage_formats::wpl::parse(&data) {
                    out.extend(wpl.instances);
                }
            }
            out
        })
        .collect();
    let all = Arc::new(all);
    if let Ok(mut c) = CACHE.get_or_init(Default::default).lock() {
        c.insert(key, Arc::clone(&all));
    }
    all
}

fn collect_placement_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_placement_files(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("img") || e.eq_ignore_ascii_case("wpl")) {
            out.push(p);
        }
    }
}

/// The map around a point (a cutscene): every detailed object an episode's
/// map files place within `radius` metres (horizontally) of one of
/// `centres`, its model loaded. Objects in `remove` (a position and a model
/// name; the cutscene's own copies replace them) are left out.
pub fn load_objects_near(
    game: &Path,
    episode: &str,
    centres: &[[f32; 3]],
    radius: f32,
    remove: &[([f32; 3], String)],
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<crate::world::MapScene> {
    let all = episode_placements(game, episode);
    let named = named_near(&texture_index(game), &all, centres, radius, remove);
    if named.is_empty() {
        bail!("no map objects within {radius:.0} m");
    }
    let near = game.join(episode.trim_end_matches('/'));
    load_placed(game, &named, &near, progress)
}

/// The placements of an episode's map; the base game's if the episode has none of its own.
fn episode_placements(game: &Path, episode: &str) -> Arc<Vec<rage_formats::wpl::Instance>> {
    let all = map_placements(game, episode);
    if all.is_empty() && !episode.is_empty() { map_placements(game, "") } else { all }
}

/// The detailed objects of `all` within `radius` metres (horizontally) of one of `centres`, by model
/// name, interiors expanded; without those in `remove` (a position and a model name).
fn named_near(
    index: &TextureIndex,
    all: &[rage_formats::wpl::Instance],
    centres: &[[f32; 3]],
    radius: f32,
    remove: &[([f32; 3], String)],
) -> Vec<(String, rage_formats::math::Mat4)> {
    let near_any =
        |p: &[f32; 3]| centres.iter().any(|c| (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) <= radius * radius);
    let removed = |name: &str, p: &[f32; 3]| {
        remove.iter().any(|(at, n)| {
            n.eq_ignore_ascii_case(name) && (0..3).map(|k| (at[k] - p[k]).powi(2)).sum::<f32>() < 2.0 * 2.0
        })
    };
    let mut seen = std::collections::HashSet::new();
    let placed = all
        .iter()
        .filter(|i| near_any(&i.position))
        // The same object in a streamed and a loose placement file.
        .filter(|i| seen.insert((i.model_hash, i.position.map(|v| (v * 100.0) as i32))));
    expand_interiors(index, placed)
        .into_iter()
        .filter(|(n, at)| !n.starts_with("0x") && !is_lod_model(n) && !removed(n, &[at[12], at[13], at[14]]))
        .collect()
}

/// Models an animation can be played on: the drawable dictionaries of the
/// peds (`componentpeds.img`, base game first, then the episodes') and of
/// the cutscene characters (`cs_*` in `cutsprops.img`, whose full facial rig
/// the `…_hi` facial animations move). Each group shares one skeleton; a
/// group is offered when it has at least half the bones the animation moves,
/// the better fitting group first.
pub fn animation_models(game: &Path, tags: &std::collections::HashSet<u16>) -> Vec<String> {
    type Skeleton = Option<std::collections::HashSet<u16>>;
    static SKELETONS: OnceLock<[Skeleton; 2]> = OnceLock::new();
    let list = |places: &[(&str, &str)], prefix: &str| -> Vec<String> {
        let mut models = Vec::new();
        for (dir, file) in places {
            let Some(path) = vfs::find_case_insensitive(game, &format!("{dir}/{file}")) else { continue };
            let Ok(a) = Gta4Archive::open_default(&path) else { continue };
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut found: Vec<String> = a
                .children(Gta4Archive::ROOT)
                .map(|i| a.entry(i).name.clone())
                .filter(|n| {
                    let l = n.to_ascii_lowercase();
                    l.ends_with(".wdd") && l.starts_with(prefix)
                })
                .map(|n| format!("{dir}/{name}/{n}"))
                .collect();
            found.sort();
            models.extend(found);
        }
        models
    };
    let groups = [
        list(
            &[
                ("pc/models/cdimages", "componentpeds.img"),
                ("TLAD/pc/models/cdimages", "componentpeds.img"),
                ("TBoGT/pc/models/cdimages", "componentpeds.img"),
            ],
            "",
        ),
        list(
            &[("pc/anim", "cutsprops.img"), ("TLAD/pc/anim", "cutsprops.img"), ("TBoGT/pc/anim", "cutsprops.img")],
            "cs_",
        ),
    ];
    let skeletons = SKELETONS.get_or_init(|| {
        groups.clone().map(|g| {
            let model = crate::models::load(game, None, g.first()?).ok()?;
            Some(model.skeleton?.bones.iter().map(|b| b.tag).collect())
        })
    });
    let bones: Vec<&u16> = tags.iter().filter(|t| **t != 0).collect();
    if bones.is_empty() {
        return Vec::new();
    }
    let mut fitting: Vec<(usize, Vec<String>)> = groups
        .into_iter()
        .zip(skeletons)
        .filter_map(|(models, skeleton)| {
            let have = bones.iter().filter(|t| skeleton.as_ref().is_some_and(|s| s.contains(t))).count();
            (have * 2 >= bones.len()).then_some((have, models))
        })
        .collect();
    fitting.sort_by_key(|f| std::cmp::Reverse(f.0));
    fitting.into_iter().flat_map(|(_, m)| m).collect()
}

/// A placement file (`.wpl`) as IPL-style text, with model names from the
/// game's `.ide` files when `game` is given; also returns the number of records.
/// Turns edited placement text back into a `.wpl`; lines unchanged from
/// `original` keep its bytes. Model names become their hash.
pub fn wpl_from_text(text: &str, original: Option<&[u8]>) -> Result<Vec<u8>> {
    let original = original.map(rage_formats::wpl::parse).transpose()?;
    let wpl = rage_formats::wpl::from_text(text, rage_core::hash::joaat, original.as_ref())?;
    Ok(rage_formats::wpl::write(&wpl))
}

/// Checks the text form of a placement file: converted to text (with model
/// names) and back it must give the same bytes. Returns the record count and
/// how many records would lose bytes without the original (left-over text).
pub fn wpl_round_trip(game: Option<&Path>, data: &[u8]) -> Result<(usize, usize)> {
    let (text, records) = wpl_to_text(game, data)?;
    anyhow::ensure!(wpl_from_text(&text, Some(data))? == data, "text form does not convert back identically");
    let plain = rage_formats::wpl::from_text(&text, rage_core::hash::joaat, None)?;
    let original = rage_formats::wpl::parse(data)?;
    anyhow::ensure!(plain.instances == original.instances, "object placements do not convert back identically");
    let lossy = plain
        .other
        .iter()
        .zip(&original.other)
        .map(|((_, a), (_, b))| a.iter().zip(b).filter(|(x, y)| x != y).count())
        .sum();
    Ok((records, lossy))
}

pub fn wpl_to_text(game: Option<&Path>, data: &[u8]) -> Result<(String, usize)> {
    let wpl = rage_formats::wpl::parse(data)?;
    let index = game.map(texture_index);
    let text = rage_formats::wpl::to_text(&wpl, |h| index.as_ref().and_then(|i| i.model_name(h)));
    Ok((text, rage_formats::wpl::record_count(&wpl)))
}

/// Header details of a compiled script (`.sco`) as (label, value) rows.
pub fn sco_rows(data: &[u8]) -> Option<Vec<(String, String)>> {
    let h = rage_formats::sco::header(data)?;
    let mut rows = vec![
        ("Format".into(), format!("GTA IV script ({})", h.format_name())),
        ("Code".into(), format!("{} bytes", h.code_size)),
        ("Static variables".into(), h.statics.to_string()),
        ("Global variables".into(), h.globals.to_string()),
        ("Flags".into(), format!("0x{:08X}", h.flags)),
        ("Signature".into(), format!("0x{:08X}", h.signature)),
    ];
    if let Ok(s) = read_sco(data)
        && let Ok(code) = s.disassemble()
    {
        rows.push(("Instructions".into(), code.len().to_string()));
        rows.push(("Functions".into(), code.iter().filter(|i| i.name == "ENTER").count().to_string()));
        rows.push(("Natives".into(), s.natives().len().to_string()));
        rows.push(("Strings".into(), s.strings().len().to_string()));
    }
    Some(rows)
}

/// Reads a script (`.sco`), decrypting it with the registered archive key.
pub fn read_sco(data: &[u8]) -> Result<rage_formats::sco::Sco> {
    let key = rage_rpf::gta4::default_key();
    let decrypt = key.as_ref().map(|k| move |b: &mut [u8]| k.decrypt(b));
    let decrypt: Option<rage_formats::sco::Decrypt> = decrypt.as_ref().map(|f| f as &dyn Fn(&mut [u8]));
    rage_formats::sco::parse(data, decrypt).map_err(|e| anyhow::anyhow!(e))
}

/// A script's disassembly as text, with a short header.
pub fn sco_listing(name: &str, data: &[u8]) -> Result<String> {
    let s = read_sco(data)?;
    let header = format!(
        "// {name}: {} bytes of code, {} statics, {} globals, {} natives, {} strings\n\
         // Native calls show the native's hash (GTA IV keeps no native names).\n",
        s.code.len(),
        s.statics.len(),
        s.globals.len(),
        s.natives().len(),
        s.strings().len()
    );
    Ok(header + &s.listing().map_err(|e| anyhow::anyhow!(e))?)
}

/// Whether FusionFix is installed: it (with the Ultimate ASI Loader) makes the
/// game load files from the `update` folder, where OpenRAGE writes changes.
pub fn update_folder_loaded(game: &Path) -> bool {
    let Some(plugins) = vfs::find_case_insensitive(game, "plugins") else { return false };
    fs::read_dir(plugins).is_ok_and(|rd| {
        rd.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.contains("fusionfix") && n.ends_with(".asi")
        })
    })
}

/// A note for changes written into the `update` folder while FusionFix is missing.
pub fn update_folder_note(game: &Path) -> Option<&'static str> {
    (is_gta4_dir(game) && !update_folder_loaded(game)).then_some(
        "FusionFix is not installed: the game only loads the update folder with it (github.com/ThirteenAG/GTAIV.EFLC.FusionFix).",
    )
}

/// The GTA IV game folder an archive belongs to (the folder holding `GTAIV.exe`).
pub fn game_folder(archive: &Path) -> Option<PathBuf> {
    archive.ancestors().skip(1).find(|d| is_gta4_dir(d)).map(Path::to_owned)
}

/// Reads `<name>.wtd` from one of the archives the index lists.
fn load_dictionary(index: &TextureIndex, name: &str, prefer: &Path) -> Option<rage_formats::ytd::TextureDictionary> {
    for path in index.archives_of(name, prefer) {
        let Ok(a) = Gta4Archive::open_default(&path) else { continue };
        let Some(id) = a.find_child(Gta4Archive::ROOT, &format!("{name}.wtd")) else { continue };
        if let Some(dict) = a.read_resource(id).ok().and_then(|r| rage_formats::ytd::parse_gta4(&r).ok()) {
            return Some(dict);
        }
    }
    None
}

/// Texture dictionaries for a model of `archive` named `stem`: the one named
/// after the model in the same archive, the ones the `.ide` files give it
/// (with their parents), and for vehicles the shared `vehshare`. Dictionaries
/// none of whose textures the model uses are left out.
pub fn model_textures(
    archive: &Gta4Archive,
    stem: &str,
    used: &[String],
    vehicle: bool,
) -> Vec<(String, rage_formats::ytd::TextureDictionary)> {
    let mut out = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let wanted = |d: &rage_formats::ytd::TextureDictionary| {
        used.is_empty() || d.textures.iter().any(|t| used.iter().any(|u| u.eq_ignore_ascii_case(&t.name)))
    };
    if let Some(id) = archive.find_child(Gta4Archive::ROOT, &format!("{stem}.wtd"))
        && let Some(dict) = archive.read_resource(id).ok().and_then(|r| rage_formats::ytd::parse_gta4(&r).ok())
    {
        names.push(stem.to_ascii_lowercase());
        out.push((format!("{stem}.wtd"), dict));
    }
    let Some(game) = game_folder(archive.path()) else { return out };
    let index = texture_index(&game);
    let prefer = archive.path().parent().unwrap_or(&game).to_owned();
    // Episodes keep their own files in TLAD/ and TBoGT/: prefer those.
    let prefer = prefer.ancestors().find(|p| p.parent() == Some(game.as_path())).map(Path::to_owned).unwrap_or(prefer);
    let mut candidates = index.dictionaries_for(stem);
    if vehicle {
        candidates.push("vehshare".into());
    }
    for name in candidates {
        if names.contains(&name) || out.len() >= 8 {
            continue;
        }
        names.push(name.clone());
        if let Some(dict) = load_dictionary(&index, &name, &prefer).filter(|d| wanted(d)) {
            out.push((format!("{name}.wtd"), dict));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_model_dictionaries_from_ide_files() {
        let mut index = TextureIndex::default();
        index.add_ide(
            "objs\nNGE_Det_MH1, NGE_MH1, 60, 0\nend\ncars\nadmiral, admiral, car, ADMIRAL\nend\ntxdp\nNGE_MH1, manhat_generic\nend\n",
        );
        assert_eq!(index.dictionaries_for("nge_det_mh1"), ["nge_mh1", "manhat_generic"]);
        assert_eq!(index.dictionaries_for("ADMIRAL"), ["admiral"]);
        assert!(index.dictionaries_for("unknown").is_empty());
        assert_eq!(index.model_name(rage_core::hash::joaat("nge_det_mh1")).as_deref(), Some("NGE_Det_MH1"));
    }

    #[test]
    fn reads_interiors() {
        let mut index = TextureIndex::default();
        index.add_ide(
            "mlo\nPortacabin, 2048, 2, 3, 2, -1, -1, -1\n\
             \tKM_ElectPlug, -0.48291, -6.84359, 0.0874268, -0.707107, 0, 0, -0.707107, 0, 384,\n\
             \tKM_PortacabinDoor, -2.40967, 0.384366, 1.24936, -0, -0, -0.707107, -0.707107, 0, 384,\n\
             mloroomstart\n\tlimbo, 1, 3, 11.5, 1.4, 3.5, -2.4, -7.0, -0.1, 1, 0, 0\n\t20, -1, -1,\n\troomend\n\
             mloportalstart\n\t1, 0, -2.46, -1.21, -0.1, -2.46, -1.21, 2.59, 21, -1, 73, 16777215, 1\nmloend\n\
             Other, 0, 1, 1, 0, -1, -1, -1\nmloend\nend\nobjs\nBM_phone7_b, phone, 50, 0\nend\n",
        );
        let inside = index.mlo_entities(rage_core::hash::joaat("portacabin")).unwrap();
        assert_eq!(inside.len(), 2);
        assert_eq!(inside[1].model, "KM_PortacabinDoor");
        assert_eq!(inside[1].position, [-2.40967, 0.384366, 1.24936]);
        assert_eq!(index.mlo_entities(rage_core::hash::joaat("other")), Some(&[][..]));
        assert_eq!(index.model_name(rage_core::hash::joaat("portacabin")).as_deref(), Some("Portacabin"));
        assert_eq!(index.dictionaries_for("bm_phone7_b"), ["phone"]);
        // Placed turned half around: the door lands where cutscene b_1 removes it.
        let wpl = rage_formats::wpl::Instance {
            position: [-1153.0557, 414.58282, 4.5726905],
            rotation: [0.0, 0.0, -1.0, 0.0],
            model_hash: rage_core::hash::joaat("portacabin"),
            flags: 0,
            lod: -1,
            extra: [0; 2],
        };
        let placed = expand_interiors(&index, std::iter::once(&wpl));
        let door = placed[1].1;
        assert!((door[12] + 1150.6).abs() < 0.1 && (door[13] - 414.2).abs() < 0.1 && (door[14] - 5.8).abs() < 0.1);
    }

    #[test]
    fn reads_car_colours() {
        let colours = parse_car_colours(
            "# colours\ncol\n#BLACK's\n10,10,10,-,black\t\t# 0 black\n255,0,51,bright,red # 1\nend\ncar\nbiff, 0,1\nend\n",
        );
        assert_eq!(colours.len(), 2);
        assert_eq!(colours[1], [1.0, 0.0, 0.2]);
    }

    #[test]
    fn recognises_low_detail_models() {
        assert!(is_lod_model("LOD_PylonA_MH11"));
        assert!(is_lod_model("slodbxe_07"));
        assert!(!is_lod_model("hk_bagelshop_mh3"));
    }

    #[test]
    fn normalizes_the_steam_folder() {
        let dir = std::env::temp_dir().join(format!("openrage-gta4-norm-{}", std::process::id()));
        let inner = dir.join("GTAIV");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join(EXECUTABLE), b"").unwrap();
        assert_eq!(normalize_dir(&dir), inner);
        assert_eq!(normalize_dir(&inner), inner);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod ide_tests;
