//! One-time key setup from the user's own game installation.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use rage_core::game::{Game, Gta5Edition};
use rage_crypto::{ExeScan, GtaVKeys, decode_codewalker_magic, scan_executable};
use rage_rpf::Rpf7;

/// The GTA V keys set up before, if they open this game's archives: switching
/// back to GTA V then needs neither a scan of the executable nor magic.dat.
pub fn cached_keys_for(game_dir: &Path) -> Option<Arc<GtaVKeys>> {
    let keys = crate::load_keys().ok().flatten()?;
    let probe = game_dir.join("common.rpf");
    (probe.is_file() && Rpf7::open(&probe, Some(Arc::clone(&keys))).is_ok()).then_some(keys)
}

pub fn find_exe(game_dir: &Path) -> Option<PathBuf> {
    // GTA V Enhanced's programs: its own first, then the Legacy one.
    Game::Gta5(Gta5Edition::Enhanced).executables().iter().map(|n| game_dir.join(n)).find(|p| p.is_file())
}

/// Where the NG keys came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Executable,
    KeyBlob,
}

/// Outcome of a successful setup.
#[derive(Debug, Clone)]
pub struct SetupReport {
    pub exe: PathBuf,
    pub scan_seconds: f32,
    pub ng_keys_in_exe: usize,
    pub ng_tables_in_exe: usize,
    pub source: KeySource,
    /// Entry count of `common.rpf`, decrypted as a proof that the keys work.
    pub verified_entries: Option<usize>,
    pub cache_path: PathBuf,
}

/// Error raised when the executable lacks the NG keys and no key blob was given.
///
/// GTA V Enhanced never has them in plain form; some updates of GTA V Legacy
/// do not either, so this says nothing about the edition.
#[derive(Debug)]
pub struct KeyBlobRequired {
    /// The executable that was scanned.
    pub exe: PathBuf,
}

impl KeyBlobRequired {
    /// The executable's file name, for messages.
    pub fn exe_name(&self) -> String {
        self.exe.file_name().map_or_else(|| self.exe.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

impl std::fmt::Display for KeyBlobRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} does not contain the NG keys in plain form (GTA V Enhanced never does, some GTA V Legacy \
             updates do not either); a CodeWalker key blob (magic.dat) is required",
            self.exe_name()
        )
    }
}

impl std::error::Error for KeyBlobRequired {}

/// CodeWalker's key blob in its repository, for people to look at.
pub const CODEWALKER_MAGIC_PAGE: &str =
    "https://github.com/dexyfex/CodeWalker/blob/master/CodeWalker.Core/Resources/magic.dat";

/// The same file at a fixed commit, so a download always gets these bytes.
const CODEWALKER_MAGIC_URL: &str = "https://raw.githubusercontent.com/dexyfex/CodeWalker/\
     485d56bec00262ed7fa472261cce7bbc6202b96e/CodeWalker.Core/Resources/magic.dat";

/// SHA-256 of that file (154,069 bytes). A download with other bytes is refused.
const CODEWALKER_MAGIC_SHA256: &str = "dc35981f822e892ced3aa81d31e7a96927d573ee28f67417592b5afeaf330832";

/// More than any key blob needs; a larger answer is not the file.
const MAGIC_MAX_BYTES: u64 = 1 << 20;

/// What a download of CodeWalker's key blob is, for asking the user first.
pub const CODEWALKER_MAGIC_NOTICE: &str = "OpenRAGE ships no keys. This downloads magic.dat from the CodeWalker \
     project on GitHub: CodeWalker's key blob, which holds Rockstar's archive keys in obfuscated form and opens \
     GTA V Legacy and Enhanced. It is saved in OpenRAGE's settings folder and only used on this computer.";

/// Downloads CodeWalker's key blob (only when the user asked for it), checks
/// that it is the expected file and saves it in OpenRAGE's settings folder.
/// Returns where it was saved.
pub fn download_codewalker_magic() -> Result<PathBuf> {
    let path = crate::paths::downloaded_magic().context("no per-user config directory available")?;
    let data =
        download_checked(CODEWALKER_MAGIC_URL, CODEWALKER_MAGIC_SHA256, MAGIC_MAX_BYTES, "magic.dat", &mut |_, _| {})?;
    save_download(&path, &data)?;
    Ok(path)
}

/// How far a download is: bytes received, and the size when the server says it.
pub type DownloadProgress<'a> = &'a mut dyn FnMut(u64, Option<u64>);

/// Downloads a file (at most `limit` bytes) and checks that it has the
/// SHA-256 `sha256`; `what` names it in errors. `progress` is called as data arrives.
pub(crate) fn download_checked(
    url: &str,
    sha256: &str,
    limit: u64,
    what: &str,
    progress: DownloadProgress,
) -> Result<Vec<u8>> {
    use sha2::{Digest, Sha256};

    let agent = crate::net::agent(std::time::Duration::from_secs(60))?;
    let response = agent.get(url).call().with_context(|| format!("downloading {what}"))?;
    let total = response.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok());
    let mut reader = response.into_body().into_with_config().limit(limit).reader();
    let data = read_with_progress(&mut reader, total, progress).with_context(|| format!("reading {what}"))?;
    let hash: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if hash != sha256 {
        bail!("the downloaded file is not the expected {what} (SHA-256 {hash})");
    }
    Ok(data)
}

/// Reads all of `reader`, calling `progress` after each piece.
fn read_with_progress(reader: &mut dyn Read, total: Option<u64>, progress: DownloadProgress) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(total.unwrap_or(0).min(64 << 20) as usize);
    let mut buf = vec![0u8; 64 << 10];
    progress(0, total);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            return Ok(data);
        }
        data.extend_from_slice(&buf[..n]);
        progress(data.len() as u64, total);
    }
}

/// Saves downloaded data at `path`: written beside it and renamed, so a
/// stopped write leaves no half file.
pub(crate) fn save_download(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    fs::write(&partial, data).with_context(|| format!("writing {}", partial.display()))?;
    fs::rename(&partial, path).with_context(|| format!("saving {}", path.display()))
}

/// Derives the key set, verifies it against `common.rpf` and caches it.
///
/// `progress` receives short human-readable status lines.
pub fn derive_keys(
    game_dir: &Path,
    exe: Option<&Path>,
    magic: Option<&Path>,
    progress: &mut dyn FnMut(&str),
) -> Result<(Arc<GtaVKeys>, SetupReport)> {
    let exe = exe_path(game_dir, exe)?;
    let (scan, scan_seconds) = scan_exe(&exe, progress)?;
    let aes = scan.aes_key.context("AES key not found — is this a GTA V executable?")?;
    let (keys, source) = choose_keys(&scan, aes, magic, &exe, progress)?;

    let keys = Arc::new(keys);
    let verified_entries = verify(game_dir, &keys, progress)?;
    let cache_path = cache(&keys)?;
    let report = SetupReport {
        exe,
        scan_seconds,
        ng_keys_in_exe: scan.ng_keys_found(),
        ng_tables_in_exe: scan.ng_tables_found(),
        source,
        verified_entries,
        cache_path,
    };
    Ok((keys, report))
}

/// The executable given, else the one found in the game folder.
fn exe_path(game_dir: &Path, exe: Option<&Path>) -> Result<PathBuf> {
    match exe {
        Some(p) => Ok(p.to_owned()),
        None => find_exe(game_dir).context("no GTA5_Enhanced.exe or GTA5.exe in the game directory"),
    }
}

/// What a scan of the executable found, and how many seconds it took.
fn scan_exe(exe: &Path, progress: &mut dyn FnMut(&str)) -> Result<(ExeScan, f32)> {
    progress(&format!("Scanning {} …", exe.display()));
    let started = Instant::now();
    let data = fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let scan = scan_executable(&data);
    Ok((scan, started.elapsed().as_secs_f32()))
}

/// The keys from the executable if it holds them, else from the key blob `magic`.
fn choose_keys(
    scan: &ExeScan,
    aes: [u8; 32],
    magic: Option<&Path>,
    exe: &Path,
    progress: &mut dyn FnMut(&str),
) -> Result<(GtaVKeys, KeySource)> {
    if let Some(keys) = GtaVKeys::from_scan(scan) {
        return Ok((keys, KeySource::Executable));
    }
    let Some(magic) = magic else { return Err(KeyBlobRequired { exe: exe.to_owned() }.into()) };
    Ok((keys_from_blob(scan, aes, magic, progress)?, KeySource::KeyBlob))
}

/// The keys from CodeWalker's key blob, checked against the executable's hash LUT.
fn keys_from_blob(scan: &ExeScan, aes: [u8; 32], magic: &Path, progress: &mut dyn FnMut(&str)) -> Result<GtaVKeys> {
    progress("Decoding key blob …");
    let blob = fs::read(magic).with_context(|| format!("reading {}", magic.display()))?;
    let contents = decode_codewalker_magic(&blob, &aes)?;
    if scan.hash_lut.is_some_and(|lut| lut != contents.hash_lut) {
        bail!("the key blob does not match this executable (hash LUT differs)");
    }
    GtaVKeys::from_magic(aes, &contents).context("key blob has an unexpected layout")
}

/// The entry count of `common.rpf` opened with `keys`, when the game has one.
fn verify(game_dir: &Path, keys: &Arc<GtaVKeys>, progress: &mut dyn FnMut(&str)) -> Result<Option<usize>> {
    let probe = game_dir.join("common.rpf");
    if !probe.is_file() {
        return Ok(None);
    }
    progress("Verifying keys against common.rpf …");
    let rpf = Rpf7::open(&probe, Some(Arc::clone(keys))).context("the keys failed to decrypt common.rpf")?;
    Ok(Some(rpf.entries().len()))
}

/// Saves the keys in the key cache; returns where.
fn cache(keys: &GtaVKeys) -> Result<PathBuf> {
    let cache_path = crate::paths::gtav_keys().context("no per-user config directory available")?;
    keys.save(&cache_path)?;
    Ok(cache_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_reports_its_progress_up_to_the_end() {
        let data: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        let mut seen = Vec::new();
        let read = read_with_progress(&mut &data[..], Some(200_000), &mut |done, total| seen.push((done, total)));
        assert_eq!(read.unwrap(), data);
        assert_eq!(seen.first(), Some(&(0, Some(200_000))));
        assert_eq!(seen.last(), Some(&(200_000, Some(200_000))));
        assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "{seen:?}");
    }

    #[test]
    fn key_blob_message_names_the_executable_not_an_edition() {
        let legacy = KeyBlobRequired { exe: PathBuf::from("/games/Grand Theft Auto V/GTA5.exe") };
        assert_eq!(legacy.exe_name(), "GTA5.exe");
        let message = legacy.to_string();
        assert!(message.starts_with("GTA5.exe does not contain the NG keys"), "{message}");
        assert!(message.contains("magic.dat"), "{message}");
        let enhanced = KeyBlobRequired { exe: PathBuf::from("GTA5_Enhanced.exe") };
        assert!(enhanced.to_string().starts_with("GTA5_Enhanced.exe "));
    }
}
