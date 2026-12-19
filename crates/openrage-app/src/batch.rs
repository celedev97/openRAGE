//! Extracting several files and folders at once, optionally converting on the
//! way out ("Export to"): texture dictionaries to PNG or DDS images, metadata
//! to XML, models to glTF, audio containers to WAV. Shared by CLI and GUI.
//!
//! Every selected path is extracted with the game's own extractor into a
//! staging folder inside the target, converted there, and then moved into
//! place. That way a failure never leaves half a file, two selected items of
//! the same name both arrive (the second one numbered), and only files of this
//! run are ever converted or renamed.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use rage_crypto::GtaVKeys;
use rage_rpf::vfs::{self, Node};

use crate::extract::{ExtractSummary, human_size};

mod convert;
mod files;

pub use files::{numbered, unique_name};

/// The folder inside the target that holds files until they are complete.
const STAGING: &str = ".openrage-extract";

/// The image format textures are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureFormat {
    Png,
    Dds,
}

/// What is converted while extracting; everything else is written as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Conversions {
    /// Texture dictionaries become a folder of images.
    pub textures: Option<TextureFormat>,
    /// Metadata files become XML text.
    pub meta_xml: bool,
    /// Models become glTF files (`.glb`) with their textures inside.
    pub models_glb: bool,
    /// Audio containers (`.awc`) become WAV files.
    pub audio_wav: bool,
    /// GTA V models and texture dictionaries become OpenIV's openFormats text files (`.odr`, `.oft`, `.odd`,
    /// `.otd`). Not part of `all`: it is the other form of the same files.
    pub openformats: bool,
}

/// The conversion of one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion {
    Textures(TextureFormat),
    Xml,
    Glb,
    Wav,
    OpenFormats,
}

/// The kinds of files that have a converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A texture or particle dictionary, or a loose `.dds`.
    Textures,
    Metadata,
    Model,
    Audio,
}

/// Models the glTF export writes: drawables, fragments and drawable dictionaries of every game.
const MODELS: [&str; 9] = [".ydr", ".yft", ".ydd", ".wdr", ".wft", ".wdd", ".#dr", ".#ft", ".#dd"];

impl Kind {
    /// The kind of the file called `name`, if it has a converter.
    pub fn of(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        if [".ytd", ".wtd", ".#td", ".ypt", ".dds"].iter().any(|ext| lower.ends_with(ext)) {
            Some(Self::Textures)
        } else if crate::metadata::is_metadata(&lower) {
            Some(Self::Metadata)
        } else if MODELS.iter().any(|ext| lower.ends_with(ext)) {
            Some(Self::Model)
        } else if crate::audio::is_audio(&lower) {
            Some(Self::Audio)
        } else {
            None
        }
    }
}

/// Whether a GTA V file has an openFormats counterpart, by its name: models, texture dictionaries and audio
/// containers.
pub fn has_openformats(name: &str) -> bool {
    crate::openformats::Kind::of_game_file(name).is_some() || crate::audio::is_audio(name)
}

impl Conversions {
    /// The names `parse` understands, for help texts.
    pub const NAMES: &'static str = "raw, png, dds, xml, glb, wav, openformats, all";

    /// `raw`, `png`, `dds`, `xml`, `glb`, `wav`, `openformats`, or `all` (PNG, XML, glTF and WAV).
    pub fn parse(name: &str) -> Option<Self> {
        let none = Self::default();
        Some(match name {
            "raw" => none,
            "png" => Self { textures: Some(TextureFormat::Png), ..none },
            "dds" => Self { textures: Some(TextureFormat::Dds), ..none },
            "xml" => Self { meta_xml: true, ..none },
            "glb" => Self { models_glb: true, ..none },
            "wav" => Self { audio_wav: true, ..none },
            "openformats" => Self { openformats: true, ..none },
            "all" => Self {
                textures: Some(TextureFormat::Png),
                meta_xml: true,
                models_glb: true,
                audio_wav: true,
                openformats: false,
            },
            _ => return None,
        })
    }

    pub fn is_raw(self) -> bool {
        self == Self::default()
    }

    /// The conversion that applies to the file called `name`.
    pub fn for_file(self, name: &str) -> Option<Conversion> {
        if self.openformats && has_openformats(name) {
            return Some(Conversion::OpenFormats);
        }
        match Kind::of(name)? {
            Kind::Textures => self.textures.map(Conversion::Textures),
            Kind::Metadata => self.meta_xml.then_some(Conversion::Xml),
            Kind::Model => self.models_glb.then_some(Conversion::Glb),
            Kind::Audio => self.audio_wav.then_some(Conversion::Wav),
        }
    }
}

pub use rage_core::game::Game;

/// The game whose files are extracted (the same extension differs between them).
/// A folder with no game, or with the programs of several, gives GTA V unless
/// one of RDR2, GTA IV is there (in that order).
pub fn game_of(game_dir: &Path) -> Game {
    use rage_core::game::Gta5Edition;
    crate::detect::game_of(game_dir, &["rdr2", "gta4", "gta5", "gta6"]).unwrap_or(Game::Gta5(Gta5Edition::Legacy))
}

/// Where the files come from.
#[derive(Clone)]
pub struct Source {
    pub game_dir: PathBuf,
    pub keys: Option<Arc<GtaVKeys>>,
    /// Read files the way the game sees them, with the mods folder applied.
    pub overlay: bool,
}

impl Source {
    fn resolve(&self, vpath: &str) -> Result<Node> {
        Ok(if self.overlay {
            rage_mods::resolve(&self.game_dir, vpath, self.keys.clone())?.0
        } else {
            vfs::resolve(&self.game_dir, vpath, self.keys.clone())?
        })
    }
}

/// One selected path and the name it gets in the target folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub vpath: String,
    pub name: String,
}

/// The jobs of a selection: every path once, and nothing that a selected
/// folder above it brings along anyway.
pub fn plan(vpaths: &[String]) -> Vec<Job> {
    let clean: Vec<String> = vpaths.iter().map(|v| v.trim_matches(['/', '\\']).replace('\\', "/")).collect();
    let mut seen = HashSet::new();
    let mut jobs = Vec::new();
    for v in &clean {
        let lower = v.to_ascii_lowercase();
        let covered = clean.iter().any(|other| {
            let other = other.to_ascii_lowercase();
            lower.len() > other.len() + 1 && lower.starts_with(&other) && lower.as_bytes()[other.len()] == b'/'
        });
        if v.is_empty() || covered || !seen.insert(lower) {
            continue;
        }
        let name = v.rsplit('/').next().unwrap_or(v).to_owned();
        jobs.push(Job { vpath: v.clone(), name });
    }
    jobs
}

/// What happened to a batch.
#[derive(Debug, Default, Clone)]
pub struct BatchSummary {
    /// The folder everything was extracted into.
    pub target: PathBuf,
    /// Files read from the game (before converting).
    pub files: u64,
    pub bytes: u64,
    /// Files that were converted.
    pub converted: u64,
    /// Files written as they are although a conversion was asked for: their
    /// kind has no converter, or converting failed.
    pub unconverted: u64,
    /// `name → new name` of everything renamed because the name was taken.
    pub renamed: Vec<String>,
    pub failures: Vec<String>,
    pub cancelled: bool,
}

impl BatchSummary {
    /// The status line for the finished batch.
    pub fn message(&self) -> String {
        if self.cancelled {
            return format!("Cancelled after {} files.", self.files);
        }
        let mut m = format!("Extracted {} files ({}) to {}", self.files, human_size(self.bytes), self.target.display());
        if self.converted + self.unconverted > 0 {
            m.push_str(&format!(" — {} converted, {} extracted as they are", self.converted, self.unconverted));
        }
        if let Some(first) = self.renamed.first() {
            m.push_str(&format!(" — {} renamed (name used twice), first: {first}", self.renamed.len()));
        }
        if let Some(first) = self.failures.first() {
            m.push_str(&format!(" — {} failures, first: {first}", self.failures.len()));
        }
        m
    }
}

/// Progress of a batch: called after every file.
#[derive(Debug, Clone, Copy)]
pub struct Step<'a> {
    /// False while extracting, true while converting.
    pub converting: bool,
    pub files: u64,
    pub bytes: u64,
    pub path: &'a str,
}

/// Extracts `vpaths` (files, folders, archives) into `out` and converts what
/// `conversions` names. A path that cannot be extracted is listed in the
/// summary's failures; the others are still extracted. Setting `cancel` stops
/// at the next file; what is complete by then stays.
pub fn extract_batch(
    source: &Source,
    vpaths: &[String],
    out: &Path,
    conversions: Conversions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Step),
) -> Result<BatchSummary> {
    fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let staging = out.join(STAGING);
    let _ = fs::remove_dir_all(&staging);
    let mut run = Run {
        source,
        game: game_of(&source.game_dir),
        conversions,
        cancel,
        progress,
        summary: BatchSummary { target: out.to_path_buf(), ..Default::default() },
        claimed: HashSet::new(),
    };
    for (n, job) in plan(vpaths).iter().enumerate() {
        if run.cancelled() {
            break;
        }
        run.job(job, &staging.join(n.to_string()), out);
    }
    let _ = fs::remove_dir_all(&staging);
    Ok(run.summary)
}

struct Run<'a> {
    source: &'a Source,
    game: Game,
    conversions: Conversions,
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(Step),
    summary: BatchSummary,
    /// Names already used at the top of the target folder (lower case).
    claimed: HashSet<String>,
}

impl Run<'_> {
    fn cancelled(&mut self) -> bool {
        self.summary.cancelled |= self.cancel.load(Ordering::Relaxed);
        self.summary.cancelled
    }

    /// Extracts one job into its staging folder, converts it and moves it into `out`.
    fn job(&mut self, job: &Job, stage: &Path, out: &Path) {
        if let Err(e) = self.extract(job, stage) {
            self.summary.failures.push(format!("{}: {e:#}", job.vpath));
        }
        if !self.conversions.is_raw() {
            let parent = job.vpath.rsplit_once('/').map_or("", |(p, _)| p).to_owned();
            self.convert_tree(stage, &parent);
        }
        self.deliver(stage, out);
    }

    fn extract(&mut self, job: &Job, stage: &Path) -> Result<()> {
        fs::create_dir_all(stage)?;
        let node = self.source.resolve(&job.vpath)?;
        let (files, bytes) = (self.summary.files, self.summary.bytes);
        let progress = &mut *self.progress;
        let mut step = |s: &ExtractSummary, path: &str| {
            progress(Step { converting: false, files: files + s.files, bytes: bytes + s.bytes, path })
        };
        let done = extract_node(node, &job.name, stage, self.cancel, &mut step)?;
        self.summary.files += done.files;
        self.summary.bytes += done.bytes;
        self.summary.failures.extend(done.failures);
        self.summary.cancelled |= done.cancelled;
        Ok(())
    }

    /// Converts the files below `stage` that have a converter; `parent` is the
    /// virtual folder the staged files come from.
    fn convert_tree(&mut self, stage: &Path, parent: &str) {
        let ctx = convert::Context { source: self.source, game: self.game };
        for (n, path) in files::walk(stage).into_iter().enumerate() {
            if self.cancelled() {
                return;
            }
            let rel = files::relative(stage, &path);
            let name = rel.rsplit('/').next().unwrap_or(&rel);
            let outcome = self.conversions.for_file(name).map(|c| {
                let vpath = if parent.is_empty() { rel.clone() } else { format!("{parent}/{rel}") };
                convert::convert(&ctx, c, &path, &vpath)
            });
            match outcome {
                Some(Ok(problems)) => {
                    self.summary.converted += 1;
                    self.summary.failures.extend(problems.into_iter().map(|p| format!("{rel}: {p}")));
                }
                Some(Err(e)) => {
                    self.summary.unconverted += 1;
                    self.summary.failures.push(format!("{rel}: not converted, extracted as it is ({e:#})"));
                }
                None => self.summary.unconverted += 1,
            }
            (self.progress)(Step { converting: true, files: n as u64 + 1, bytes: 0, path: &rel });
        }
    }

    /// Moves what a job staged into the target folder, under a name not used yet in this run.
    fn deliver(&mut self, stage: &Path, out: &Path) {
        for name in files::children(stage) {
            let free = unique_name(&name, &mut self.claimed);
            if free != name {
                self.summary.renamed.push(format!("{name} → {free}"));
            }
            if let Err(e) = files::move_merge(&stage.join(&name), &out.join(&free)) {
                self.summary.failures.push(format!("{free}: {e}"));
            }
        }
    }
}

type NodeProgress<'a> = &'a mut dyn FnMut(&ExtractSummary, &str);

/// Extracts what `node` stands for below `stage`, as a file or folder called `name`.
fn extract_node(
    node: Node,
    name: &str,
    stage: &Path,
    cancel: &AtomicBool,
    progress: NodeProgress,
) -> Result<ExtractSummary> {
    match node {
        Node::ArchiveFile(rpf, id) | Node::ArchiveDir(rpf, id) => {
            crate::extract::extract_entry(&rpf, id, stage, false, cancel, progress)
        }
        Node::Gta4Dir(a, id) | Node::Gta4File(a, id) => crate::gta4::extract(&a, id, stage, cancel, progress),
        Node::PlainFile(path) => copy_plain(&path, name, stage),
        Node::Dir(_) => bail!("a folder on disk; only archives and what is inside them can be extracted"),
        other => extract_flat(other, name, stage, cancel, progress),
    }
}

/// Red Dead Redemption 2 and GTA VI archives: their folders are only paths,
/// so a folder is extracted into one named after it.
fn extract_flat(
    node: Node,
    name: &str,
    stage: &Path,
    cancel: &AtomicBool,
    progress: NodeProgress,
) -> Result<ExtractSummary> {
    let folder = || vfs::safe_relative_path(name).map(|n| stage.join(n)).with_context(|| format!("unsafe name {name}"));
    match node {
        Node::Rpf8File(rpf, i) => crate::extract::extract_rpf8(&rpf, "", Some(i), stage, cancel, progress),
        Node::Rpf8Dir(rpf, dir) => crate::extract::extract_rpf8(&rpf, &dir, None, &folder()?, cancel, progress),
        Node::Rpf9File(rpf, i) => crate::rpf9::extract(&rpf, "", Some(i), stage, false, cancel, progress),
        Node::Rpf9Dir(rpf, dir) => crate::rpf9::extract(&rpf, &dir, None, &folder()?, false, cancel, progress),
        _ => bail!("cannot be extracted"),
    }
}

/// A loose file of the game folder is copied.
fn copy_plain(path: &Path, name: &str, stage: &Path) -> Result<ExtractSummary> {
    let safe = vfs::safe_relative_path(name).with_context(|| format!("unsafe name {name}"))?;
    let target = stage.join(safe);
    let bytes = fs::copy(path, &target).with_context(|| format!("copying {}", path.display()))?;
    Ok(ExtractSummary { target, files: 1, bytes, ..Default::default() })
}

#[cfg(test)]
mod tests;
