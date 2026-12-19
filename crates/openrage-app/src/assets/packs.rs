//! Packs of preview pictures, one per game, that the asset explorer downloads
//! when the user agrees. They are releases of [`REPOSITORY`]: the tag is
//! `<game>-<date>` (`gta5-2026.12.14`), and the release holds `<game>.zip`
//! and a `SHA256SUMS.txt` that lists it. The zip stores the pictures as
//! `<game>/<category>/<name>.webp`, the same paths as [`super::thumbs::relative_path`].
//!
//! The pack stays one file in the cache folder; pictures are read from it as
//! cards come into view.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::Category;

/// The GitHub repository whose releases are the packs.
pub const REPOSITORY: &str = "openRAGE-org/openrage-thumbnails";

const RELEASES_API: &str = "https://api.github.com/repos/openRAGE-org/openrage-thumbnails/releases?per_page=50";

const CHECKSUMS: &str = "SHA256SUMS.txt";

/// Largest answer of the release list and largest pack that are read.
const MAX_LIST_BYTES: u64 = 8 << 20;
const MAX_PACK_BYTES: u64 = 1 << 30;

/// Largest picture in a pack (they are 256 × 192 WebP, a few KB each).
const MAX_PICTURE_BYTES: u64 = 4 << 20;

/// The newest pack of a game on GitHub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The release's tag (`gta5-2026.12.14`).
    pub tag: String,
    /// Where `<game>.zip` and the checksum list are downloaded from.
    pub url: String,
    pub sums_url: String,
    /// Size of the zip in bytes.
    pub size: u64,
}

/// The newest pack of `game` in an answer of GitHub's release list: the
/// release published last that is not a draft or pre-release, whose tag
/// starts with `<game>-` and that holds `<game>.zip` and `SHA256SUMS.txt`.
/// The list's own order says nothing about two releases without a commit
/// between them: GitHub gives both the commit's date as creation date.
pub fn offer_from_releases(json: &str, game: &str) -> Result<Option<Offer>> {
    let value: serde_json::Value = serde_json::from_str(json).context("reading GitHub's list of releases")?;
    let list = value.as_array().context("GitHub's answer is not a list of releases")?;
    let offers = list.iter().rev().filter_map(|r| Some((r["published_at"].as_str(), offer_of(r, game)?)));
    Ok(offers.max_by_key(|(published, _)| *published).map(|(_, offer)| offer))
}

/// The pack of `game` that one release offers, if it is finished and has one.
fn offer_of(release: &serde_json::Value, game: &str) -> Option<Offer> {
    let flag = |key: &str| release[key].as_bool() == Some(true);
    if flag("draft") || flag("prerelease") {
        return None;
    }
    let tag =
        release["tag_name"].as_str().filter(|t| t.strip_prefix(game).is_some_and(|rest| rest.starts_with('-')))?;
    let assets = release["assets"].as_array()?;
    let asset = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name));
    let pack = asset(&format!("{game}.zip"))?;
    let sums = asset(CHECKSUMS)?;
    Some(Offer {
        tag: tag.to_owned(),
        url: pack["browser_download_url"].as_str()?.to_owned(),
        sums_url: sums["browser_download_url"].as_str()?.to_owned(),
        size: pack["size"].as_u64().unwrap_or(0),
    })
}

/// Asks GitHub for the newest pack of `game`; `None` when there is none yet.
pub fn latest(game: &str) -> Result<Option<Offer>> {
    let text = crate::net::agent(Duration::from_secs(20))?
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("asking GitHub for the picture packs")?
        .into_body()
        .with_config()
        .limit(MAX_LIST_BYTES)
        .read_to_string()
        .context("reading GitHub's list of picture packs")?;
    offer_from_releases(&text, game)
}

/// The folder the packs are kept in (`<cache dir>/openrage/thumb-packs`).
pub fn folder() -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join("thumb-packs"))
}

/// Where the pack of `game` is kept.
pub fn pack_path(game: &str) -> Option<PathBuf> {
    Some(folder()?.join(format!("{game}.zip")))
}

fn tag_path(game: &str) -> Option<PathBuf> {
    Some(folder()?.join(format!("{game}.tag")))
}

/// The tag of the pack of `game` on this computer.
pub fn installed_tag(game: &str) -> Option<String> {
    let tag = fs::read_to_string(tag_path(game)?).ok()?;
    Some(tag.trim().to_owned()).filter(|t| !t.is_empty() && pack_path(game).is_some_and(|p| p.is_file()))
}

/// Whether `offer` is newer than the pack on this computer (or there is none).
pub fn is_new(game: &str, offer: &Offer) -> bool {
    installed_tag(game).as_deref() != Some(offer.tag.as_str())
}

/// Downloads the pack `offer` of `game`, checks it against the release's
/// checksum list and its contents, and puts it in place of the old one.
/// Returns the number of pictures. `progress` gets the bytes received and the size.
pub fn install(game: &str, offer: &Offer, progress: crate::setup::DownloadProgress) -> Result<usize> {
    if offer.size > MAX_PACK_BYTES {
        bail!("the picture pack {} is larger than expected ({} bytes)", offer.tag, offer.size);
    }
    let expected = published_hash(game, offer)?;
    let data = crate::setup::download_checked(&offer.url, &expected, MAX_PACK_BYTES, "picture pack", progress)?;
    let count = check(&data, game)?;
    save(game, offer, &data)?;
    Ok(count)
}

/// The SHA-256 the release's checksum list gives for `<game>.zip`.
fn published_hash(game: &str, offer: &Offer) -> Result<String> {
    let sums = crate::net::agent(Duration::from_secs(20))?
        .get(&offer.sums_url)
        .call()
        .with_context(|| format!("downloading {CHECKSUMS}"))?
        .into_body()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .with_context(|| format!("reading {CHECKSUMS}"))?;
    let name = format!("{game}.zip");
    crate::update::expected_hash(&sums, &name)
        .with_context(|| format!("{CHECKSUMS} of {} lists no {name}: not using it unchecked", offer.tag))
}

/// Puts a checked pack in place of the old one and notes its tag.
fn save(game: &str, offer: &Offer, data: &[u8]) -> Result<()> {
    let path = pack_path(game).context("no cache folder for the picture pack")?;
    let dir = path.parent().context("no cache folder for the picture pack")?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let part = dir.join(format!("{game}.zip.part"));
    fs::write(&part, data).with_context(|| format!("writing {}", part.display()))?;
    forget(game);
    fs::rename(&part, &path).with_context(|| format!("replacing {}", path.display()))?;
    let tag = tag_path(game).context("no cache folder for the picture pack")?;
    fs::write(&tag, format!("{}\n", offer.tag)).with_context(|| format!("writing {}", tag.display()))?;
    forget(game);
    Ok(())
}

/// Checks that a pack holds only pictures of `game` at the right places and
/// returns how many. Nothing outside `<game>/<category>/` is accepted.
pub fn check(data: &[u8], game: &str) -> Result<usize> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).context("the picture pack is not a zip file")?;
    let mut count = 0;
    for i in 0..zip.len() {
        let file = zip.by_index(i).context("reading the picture pack")?;
        if !file.is_dir() {
            check_picture(file, game)?;
            count += 1;
        }
    }
    if count == 0 {
        bail!("the picture pack holds no pictures of {game}");
    }
    Ok(count)
}

/// Checks one file of a pack: a WebP picture of `game` at its place, not too large.
fn check_picture(mut file: zip::read::ZipFile<'_, std::io::Cursor<&[u8]>>, game: &str) -> Result<()> {
    let name = file.name().context("reading the picture pack")?.into_owned();
    if !is_picture_path(&name, game) {
        bail!("the picture pack holds {name:?}, which is not a picture of {game}");
    }
    if file.size() > MAX_PICTURE_BYTES {
        bail!("{name} in the picture pack is too large ({} bytes)", file.size());
    }
    let mut head = [0u8; 12];
    file.read_exact(&mut head).with_context(|| format!("reading {name} in the picture pack"))?;
    if &head[..4] != b"RIFF" || &head[8..12] != b"WEBP" {
        bail!("{name} in the picture pack is not a WebP picture");
    }
    Ok(())
}

/// Whether `name` is `<game>/<category>/<file>.webp` with a known category and
/// a plain file name.
pub fn is_picture_path(name: &str, game: &str) -> bool {
    let mut parts = name.split('/');
    let (Some(g), Some(category), Some(file), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".webp") else { return false };
    g == game
        && Category::ALL.iter().any(|c| c.key() == category)
        && !stem.is_empty()
        && !stem.starts_with('.')
        && !file.contains(['\\', ':'])
}

/// What a pack is read from.
pub trait ReadSeek: Read + std::io::Seek + Send {}
impl<T: Read + std::io::Seek + Send> ReadSeek for T {}

/// A pack opened for reading pictures.
pub struct Pack {
    zip: Mutex<zip::ZipArchive<Box<dyn ReadSeek>>>,
    names: HashSet<String>,
}

impl Pack {
    pub fn open(path: &Path) -> Result<Self> {
        let file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::from_reader(Box::new(file)).with_context(|| format!("reading {}", path.display()))
    }

    /// A pack read from `reader` (a file, or bytes in memory).
    pub fn from_reader(reader: Box<dyn ReadSeek>) -> Result<Self> {
        let zip = zip::ZipArchive::new(reader).context("the picture pack is not a zip file")?;
        let names = zip.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
        Ok(Self { zip: Mutex::new(zip), names })
    }

    /// Whether the pack has a picture at `path` (`gta5/vehicles/adder.webp`).
    pub fn contains(&self, path: &str) -> bool {
        self.names.contains(path)
    }

    /// The picture at `path`, if the pack has it.
    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        if !self.contains(path) {
            return None;
        }
        let mut zip = self.zip.lock().unwrap_or_else(PoisonError::into_inner);
        let file = zip.by_name(path).ok()?;
        let mut data = Vec::with_capacity(file.size().min(MAX_PICTURE_BYTES) as usize);
        file.take(MAX_PICTURE_BYTES).read_to_end(&mut data).ok()?;
        Some(data)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// The opened packs by game; `None` when a game has none on this computer.
static OPENED: Mutex<Vec<(String, Option<Arc<Pack>>)>> = Mutex::new(Vec::new());

/// The pack of `game` on this computer, opened once.
pub fn opened(game: &str) -> Option<Arc<Pack>> {
    let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, pack)) = opened.iter().find(|(g, _)| g == game) {
        return pack.clone();
    }
    // A pack that cannot be read counts as none; downloading it again replaces it.
    let pack = pack_path(game).filter(|p| p.is_file()).and_then(|p| Pack::open(&p).ok()).map(Arc::new);
    opened.push((game.to_owned(), pack.clone()));
    pack
}

/// Closes the pack of `game`, so the next [`opened`] reads it again.
pub fn forget(game: &str) {
    OPENED.lock().unwrap_or_else(PoisonError::into_inner).retain(|(g, _)| g != game);
}

#[cfg(test)]
mod tests;
