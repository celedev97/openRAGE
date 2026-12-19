//! Update check and self-update from OpenRAGE's GitHub releases.
//!
//! The check asks GitHub's API for the list of releases (at most once a day
//! when it runs on its own; the answer is kept in the cache folder) and picks
//! the newest version above the running one. Installing downloads the file
//! of the release that matches how OpenRAGE was installed, checks it against
//! the release's `SHA256SUMS.txt` and puts it in place:
//!
//! * AppImage: the new AppImage replaces the old file (`$APPIMAGE`);
//! * the folder of a release archive (`.tar.gz`, `.zip`): every file of the
//!   new archive replaces the one of the same name (other files, such as
//!   plugins added by hand, stay). On Windows a running program cannot be
//!   overwritten, only renamed: the old one is renamed to `*.openrage-old`
//!   and removed at the next start ([`clean_up`]).
//!
//! The Flatpak and builds that do not come from a release (from source, or
//! packaged by a distribution) are only told that there is a new version:
//! they are updated the way they were installed.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

/// The releases, newest first (GitHub's REST API).
pub const RELEASES_API: &str = "https://api.github.com/repos/Two-Play/openrage/releases?per_page=30";
/// The release page for people.
pub const RELEASES_PAGE: &str = "https://github.com/Two-Play/openrage/releases";
/// How long an answer of GitHub is used again before the check on its own asks anew.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// The release's checksums, `sha256sum` format.
const CHECKSUMS: &str = "SHA256SUMS.txt";
/// Folder in the installation folder where an update is downloaded and unpacked.
const STAGING: &str = ".openrage-update";
/// What a replaced file is renamed to on Windows until the next start.
const OLD_SUFFIX: &str = ".openrage-old";
const MAX_LIST_BYTES: u64 = 8 << 20;
const MAX_DOWNLOAD_BYTES: u64 = 1 << 30;

/// A release version: `major.minor.patch`, optionally `-pre` (build metadata after `+` is ignored).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl Version {
    /// `v0.8.0`, `0.8.0`, `0.8.0-beta.2`, `0.8` …; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split('+').next()?;
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre.to_owned())),
            Some(_) => return None,
            None => (text, None),
        };
        let [major, minor, patch] = version_numbers(core)?;
        Some(Self { major, minor, patch, pre })
    }

    /// The version of the running program.
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("the package version is a valid version")
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

/// `1.2.3` or `1.2` (patch 0) or `1` (minor and patch 0); `None` for more parts or no number.
fn version_numbers(core: &str) -> Option<[u64; 3]> {
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut numbers = [0u64; 3];
    for (n, p) in numbers.iter_mut().zip(&parts) {
        *n = p.parse().ok()?;
    }
    Some(numbers)
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| {
            match (&self.pre, &other.pre) {
                (None, None) => Equal,
                // A pre-release comes before its release.
                (None, Some(_)) => Greater,
                (Some(_), None) => Less,
                (Some(a), Some(b)) => compare_pre(a, b),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Pre-release parts compare as numbers when both are numbers (`beta.10` after
/// `beta.9`), else as text; numbers come first, and more parts come later.
fn compare_pre(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        let order = match (a.next(), b.next()) {
            (None, None) => return Equal,
            (None, Some(_)) => return Less,
            (Some(_), None) => return Greater,
            (Some(x), Some(y)) => match (x.parse::<u64>(), y.parse::<u64>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                (Ok(_), Err(_)) => Less,
                (Err(_), Ok(_)) => Greater,
                (Err(_), Err(_)) => x.cmp(y),
            },
        };
        if order != Equal {
            return order;
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

/// A published release.
#[derive(Clone, Debug)]
pub struct Release {
    /// The git tag, e.g. `v0.8.0` (the file names of the release contain it).
    pub tag: String,
    pub version: Version,
    pub prerelease: bool,
    /// The release's page on GitHub.
    pub page: String,
    /// The release notes (Markdown).
    pub notes: String,
    pub assets: Vec<Asset>,
}

/// A file attached to a release.
#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The releases in an answer of GitHub's API (drafts and tags that are not a version are left out).
pub fn parse_releases(json: &str) -> Result<Vec<Release>> {
    let value: serde_json::Value = serde_json::from_str(json).context("reading GitHub's list of releases")?;
    let list = value.as_array().context("GitHub's answer is not a list of releases")?;
    Ok(list.iter().filter_map(release_from_json).collect())
}

fn release_from_json(r: &serde_json::Value) -> Option<Release> {
    if r["draft"].as_bool() == Some(true) {
        return None;
    }
    let tag = r["tag_name"].as_str()?;
    let version = Version::parse(tag)?;
    let assets = r["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|a| {
                    Some(Asset {
                        name: a["name"].as_str()?.to_owned(),
                        url: a["browser_download_url"].as_str()?.to_owned(),
                        size: a["size"].as_u64().unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Release {
        tag: tag.to_owned(),
        prerelease: r["prerelease"].as_bool().unwrap_or(false) || version.is_prerelease(),
        version,
        page: r["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_owned(),
        notes: r["body"].as_str().unwrap_or_default().to_owned(),
        assets,
    })
}

/// The newest release above `current` (pre-releases only with `prereleases`).
pub fn newest<'a>(releases: &'a [Release], current: &Version, prereleases: bool) -> Option<&'a Release> {
    releases
        .iter()
        .filter(|r| prereleases || !r.prerelease)
        .filter(|r| r.version > *current)
        .max_by(|a, b| a.version.cmp(&b.version))
}

fn cache_file() -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join("releases.json"))
}

/// The cached answer of GitHub if it is younger than `max_age`.
fn cached_answer(max_age: Duration) -> Option<String> {
    let path = cache_file()?;
    let age = SystemTime::now().duration_since(fs::metadata(&path).ok()?.modified().ok()?).ok()?;
    (age < max_age).then(|| fs::read_to_string(&path).ok()).flatten()
}

/// The published releases: asks GitHub, or with `max_age` takes the last
/// answer when it is younger than that.
pub fn releases(max_age: Option<Duration>) -> Result<Vec<Release>> {
    if let Some(text) = max_age.and_then(cached_answer)
        && let Ok(list) = parse_releases(&text)
    {
        return Ok(list);
    }
    let text = crate::net::agent(Duration::from_secs(20))?
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("asking GitHub for OpenRAGE's releases")?
        .into_body()
        .with_config()
        .limit(MAX_LIST_BYTES)
        .read_to_string()
        .context("reading GitHub's list of releases")?;
    let list = parse_releases(&text)?;
    if let Some(path) = cache_file() {
        let _ = path.parent().map(fs::create_dir_all);
        let _ = fs::write(path, &text);
    }
    Ok(list)
}

/// A newer release, if there is one. Without `force` GitHub is asked at most
/// once in [`CHECK_EVERY`] (for the check at start).
pub fn check(prereleases: bool, force: bool) -> Result<Option<Release>> {
    let list = releases((!force).then_some(CHECK_EVERY))?;
    Ok(newest(&list, &Version::current(), prereleases).cloned())
}

/// How the running OpenRAGE was installed, which decides how it is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// The AppImage at this path.
    AppImage(PathBuf),
    /// An unpacked release archive in this folder.
    Folder(PathBuf),
    /// The Flatpak.
    Flatpak,
    /// Built from source or packaged by someone else.
    Unmanaged,
}

impl Install {
    /// How the running program was installed.
    pub fn detect() -> Self {
        if std::env::var_os("FLATPAK_ID").is_some() {
            return Self::Flatpak;
        }
        if let Some(path) = std::env::var_os("APPIMAGE").map(PathBuf::from)
            && path.is_file()
        {
            return Self::AppImage(path);
        }
        // Only decides where the update goes: the folder the running program
        // already runs from (resolved through links), and only when it is a
        // release folder (checked below).
        let exe = std::env::current_exe(); // nosemgrep: rust.lang.security.current-exe.current-exe
        let dir = exe.and_then(|e| e.canonicalize()).ok().and_then(|e| e.parent().map(Path::to_path_buf));
        match dir {
            Some(dir) if is_release_folder(&dir) => Self::Folder(dir),
            _ => Self::Unmanaged,
        }
    }
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// A folder unpacked from a release archive: both programs next to the
/// licence files the archive carries (a build folder has none of these).
fn is_release_folder(dir: &Path) -> bool {
    ["NOTICE.md", "THIRD_PARTY_LICENSES.md", &exe("openrage"), &exe("openrage-gui")]
        .iter()
        .all(|f| dir.join(f).is_file())
}

/// The release archive for this system, as the release workflow names it.
fn archive_name(tag: &str) -> Option<String> {
    let system = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64.tar.gz"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x86_64.zip"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64.tar.gz"
    } else {
        return None;
    };
    Some(format!("openrage-{tag}-{system}"))
}

/// The file of a release that updates this installation.
fn asset_name(install: &Install, tag: &str) -> Option<String> {
    match install {
        Install::AppImage(_) if cfg!(all(target_os = "linux", target_arch = "x86_64")) => {
            Some(format!("openrage-{tag}-x86_64.AppImage"))
        }
        Install::Folder(_) => archive_name(tag),
        _ => None,
    }
}

/// The file that updates this installation, or why OpenRAGE cannot update itself.
pub fn installable<'a>(release: &'a Release, install: &Install) -> Result<&'a Asset, String> {
    let name = match install {
        Install::Flatpak => {
            return Err("This is the Flatpak: install the new .flatpak from the release page, or update it \
                        the way you installed it."
                .to_owned());
        }
        Install::Unmanaged => {
            return Err("This OpenRAGE was not installed from a release download (it was built from source \
                        or packaged by someone else): update it the way you installed it."
                .to_owned());
        }
        _ => asset_name(install, &release.tag).ok_or("The releases have no download for this system.")?,
    };
    release
        .assets
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("Release {} has no {name} (yet): download it from the release page.", release.tag))
}

/// Downloads the release, checks it and installs it over the running
/// OpenRAGE. `progress` gets the bytes downloaded and the size. The running
/// program goes on as it is: the new version starts with the next start
/// ([`restart`]).
pub fn install(release: &Release, install: &Install, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let asset = installable(release, install).map_err(anyhow::Error::msg)?;
    let agent = crate::net::agent(Duration::from_secs(30 * 60))?;
    let expected = published_hash(&agent, release, &asset.name)?;
    match install {
        Install::AppImage(path) => install_appimage(&agent, asset, &expected, path, progress),
        Install::Folder(dir) => install_folder(&agent, asset, &expected, dir, progress),
        Install::Flatpak | Install::Unmanaged => unreachable!("installable() refused these"),
    }
}

/// The SHA-256 the release's `SHA256SUMS.txt` gives for `name`.
fn published_hash(agent: &ureq::Agent, release: &Release, name: &str) -> Result<String> {
    let sums = release
        .assets
        .iter()
        .find(|a| a.name == CHECKSUMS)
        .with_context(|| format!("release {} has no {CHECKSUMS}: not installing it unchecked", release.tag))?;
    let sums = agent
        .get(&sums.url)
        .call()
        .with_context(|| format!("downloading {CHECKSUMS}"))?
        .into_body()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .with_context(|| format!("reading {CHECKSUMS}"))?;
    expected_hash(&sums, name).with_context(|| format!("{CHECKSUMS} of release {} lists no {name}", release.tag))
}

/// Downloads the new AppImage next to the old one and puts it in its place.
fn install_appimage(
    agent: &ureq::Agent,
    asset: &Asset,
    expected: &str,
    path: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let part = with_suffix(path, ".update-part");
    download(agent, asset, &part, expected, progress)?;
    make_executable(&part)?;
    fs::rename(&part, path).with_context(|| format!("replacing {}", path.display()))
}

/// Downloads and unpacks the release archive inside the installation folder,
/// then moves its files over the installed ones.
fn install_folder(
    agent: &ureq::Agent,
    asset: &Asset,
    expected: &str,
    dir: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let staging = dir.join(STAGING);
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).with_context(|| format!("cannot write into {} (no permission?)", dir.display()))?;
    let file = staging.join(&asset.name);
    download(agent, asset, &file, expected, progress)?;
    let unpacked = staging.join("unpacked");
    unpack(&file, &unpacked)?;
    let root = single_folder(&unpacked)?;
    replace_tree(&root, dir)?;
    let _ = fs::remove_dir_all(&staging);
    Ok(())
}

/// The SHA-256 a `sha256sum` listing gives for `name`.
pub(crate) fn expected_hash(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Downloads `asset` to `to` and checks its SHA-256 (the file is removed when it does not match).
fn download(
    agent: &ureq::Agent,
    asset: &Asset,
    to: &Path,
    expected: &str,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    if asset.size > MAX_DOWNLOAD_BYTES {
        bail!("{} is larger than expected ({} bytes)", asset.name, asset.size);
    }
    let mut body = agent
        .get(&asset.url)
        .call()
        .with_context(|| format!("downloading {}", asset.name))?
        .into_body()
        .into_with_config()
        .limit(MAX_DOWNLOAD_BYTES)
        .reader();
    let mut out = fs::File::create(to).with_context(|| format!("cannot write {} (no permission?)", to.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 << 10];
    let mut done = 0u64;
    loop {
        let n = body.read(&mut buf).with_context(|| format!("downloading {}", asset.name))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).with_context(|| format!("writing {}", to.display()))?;
        done += n as u64;
        progress(done, asset.size.max(done));
    }
    out.sync_all().ok();
    drop(out);
    let hash: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if hash != expected {
        let _ = fs::remove_file(to);
        bail!("{} does not match its checksum (SHA-256 {hash}, expected {expected}); nothing was changed", asset.name);
    }
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .with_context(|| format!("making {} executable", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}

/// Unpacks a `.zip` or `.tar.gz` (entries that would leave `to` are refused by both readers).
fn unpack(archive: &Path, to: &Path) -> Result<()> {
    let file = fs::File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.ends_with(".zip") {
        zip::ZipArchive::new(file).and_then(|mut z| z.extract(to)).with_context(|| format!("unpacking {name}"))
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(to).with_context(|| format!("unpacking {name}"))
    }
}

/// The one folder a release archive holds (`openrage-<tag>-<system>`).
fn single_folder(dir: &Path) -> Result<PathBuf> {
    let entries: Vec<PathBuf> = fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect::<Vec<_>>();
    match entries.as_slice() {
        [one] if one.is_dir() && is_release_folder(one) => Ok(one.clone()),
        _ => bail!("the download does not look like an OpenRAGE release; nothing was changed"),
    }
}

/// Moves every file below `from` to the same place below `to`.
fn replace_tree(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let src = entry.path();
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&dest).with_context(|| format!("creating {}", dest.display()))?;
            replace_tree(&src, &dest)?;
        } else {
            replace_file(&src, &dest)?;
        }
    }
    Ok(())
}

fn replace_file(src: &Path, dest: &Path) -> Result<()> {
    // Windows cannot replace a running program, but it can rename it.
    if cfg!(windows) && dest.exists() {
        let old = with_suffix(dest, OLD_SUFFIX);
        let _ = fs::remove_file(&old);
        fs::rename(dest, &old).with_context(|| format!("moving {} aside", dest.display()))?;
    }
    fs::rename(src, dest).with_context(|| format!("replacing {}", dest.display()))
}

/// Removes what an update left behind (the files replaced while they ran, an
/// unfinished download). Call it at start.
pub fn clean_up() {
    match Install::detect() {
        Install::Folder(dir) => {
            let _ = fs::remove_dir_all(dir.join(STAGING));
            remove_old_files(&dir);
        }
        Install::AppImage(path) => {
            let _ = fs::remove_file(with_suffix(&path, ".update-part"));
        }
        Install::Flatpak | Install::Unmanaged => {}
    }
}

fn remove_old_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if entry.file_name() != STAGING {
                remove_old_files(&path);
            }
        } else if path.to_string_lossy().ends_with(OLD_SUFFIX) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Starts the (updated) graphical OpenRAGE again; the caller then quits.
pub fn restart(install: &Install) -> Result<()> {
    let program = match install {
        Install::AppImage(path) => path.clone(),
        Install::Folder(dir) => dir.join(exe("openrage-gui")),
        Install::Flatpak | Install::Unmanaged => bail!("OpenRAGE cannot restart itself here"),
    };
    std::process::Command::new(&program).spawn().with_context(|| format!("starting {}", program.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests;
