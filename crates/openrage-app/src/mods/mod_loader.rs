//! What GTA V needs to load its `mods` folder, and getting it when it is missing.
//!
//! The game does not look into `mods` by itself. An ASI plugin makes it do so (`OpenIV.asi`, `OpenRPF.asi` or
//! the open-source `RageOpenV.asi`), and an ASI loader loads that plugin when the game starts. With a `mods`
//! folder but without either of them, nothing in it reaches the game.
//!
//! OpenRAGE ships neither file. On request it downloads the open-source ones from their authors' releases on
//! GitHub, checks them against a known SHA-256 and puts them into the game folder; undo removes them again.

use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::asi;
use crate::journal::Journal;

/// A file taken from an archive of a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Download {
    /// What it is called in messages.
    pub what: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    /// The file inside the archive.
    pub file: &'static str,
    /// Its name in the game folder.
    pub install_as: &'static str,
    /// Its project's page.
    pub page: &'static str,
}

/// RageOpenV 1.0 by Chiheb-Bacha (GPL-3.0): loads the `mods` folder, for GTA V Legacy and Enhanced.
pub const RAGEOPENV: Download = Download {
    what: "RageOpenV",
    url: "https://github.com/Chiheb-Bacha/RageOpenV/releases/download/v1.0/RageOpenV.zip",
    sha256: "c39d574caa9db4462b20110e87a8229e48deeb2819883800c8e54f1c6c80548c",
    file: "RageOpenV.asi",
    install_as: "RageOpenV.asi",
    page: "https://github.com/Chiheb-Bacha/RageOpenV",
};

/// Ultimate ASI Loader 10.1.2 by ThirteenAG (MIT), 64 bit, as `dinput8.dll`.
pub const ASI_LOADER: Download = Download {
    what: "Ultimate ASI Loader",
    url: "https://github.com/ThirteenAG/Ultimate-ASI-Loader/releases/download/v10.1.2/\
          Ultimate-ASI-Loader-NoPDB_x64.zip",
    sha256: "b0ba9ddb919ea41f206c3acfbb016264bfecbb4a1683a8c3529ce02eec330c9f",
    file: "dinput8.dll",
    install_as: "dinput8.dll",
    page: "https://github.com/ThirteenAG/Ultimate-ASI-Loader",
};

/// The same Ultimate ASI Loader as `xinput1_4.dll`: GTA V Enhanced does not import `dinput8.dll` (it imports
/// `xinput1_4.dll`), so a loader of that name is never loaded when the game starts.
pub const ASI_LOADER_ENHANCED: Download = Download { install_as: "xinput1_4.dll", ..ASI_LOADER };

/// Largest archive that is downloaded, and largest file taken out of one.
const MAX_BYTES: u64 = 32 << 20;

/// The plugins that make the game load its `mods` folder.
const PLUGINS: [&str; 3] = ["openiv.asi", "openrpf.asi", "rageopenv.asi"];

/// What a game with a `mods` folder lacks to load it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missing {
    /// No plugin that loads the `mods` folder.
    pub plugin: bool,
    /// No ASI loader that would load such a plugin.
    pub asi_loader: bool,
    /// The game is GTA V Enhanced, which takes its loader under another name.
    pub enhanced: bool,
}

impl Missing {
    /// The files that fill the gaps.
    pub fn downloads(self) -> Vec<Download> {
        let mut out = Vec::new();
        if self.asi_loader {
            out.push(if self.enhanced { ASI_LOADER_ENHANCED } else { ASI_LOADER });
        }
        if self.plugin {
            out.push(RAGEOPENV);
        }
        out
    }

    /// What is missing, and what can be done about it.
    pub fn hint(self) -> String {
        let lacks = match (self.plugin, self.asi_loader) {
            (true, true) => "there is neither an ASI loader nor a plugin that loads it (OpenIV.asi, RageOpenV.asi)",
            (true, false) => "there is no plugin that loads it (OpenIV.asi, RageOpenV.asi)",
            _ => "there is no ASI loader for the plugin that loads it",
        };
        let offered: Vec<&str> = self.downloads().iter().map(|d| d.what).collect();
        format!(
            "The game does not load the mods folder: {lacks}. OpenRAGE can download the open-source {} from GitHub \
             and put {} into the game folder (not part of OpenRAGE; for story mode only).",
            offered.join(" and the "),
            if offered.len() == 1 { "it" } else { "them" }
        )
    }
}

/// What the GTA V in `game_dir` lacks to load its `mods` folder. `None` when it is no GTA V, has nothing in
/// `mods`, or has everything.
pub fn missing(game_dir: &Path) -> Option<Missing> {
    let status = asi::status(game_dir).ok()?;
    if !has_files(&game_dir.join("mods"), 0) {
        return None;
    }
    let plugin = !status.mods.iter().any(|m| m.enabled && PLUGINS.contains(&m.name.to_ascii_lowercase().as_str()));
    let missing = Missing { plugin, asi_loader: status.loader().is_none(), enhanced: status.enhanced };
    (missing.plugin || missing.asi_loader).then_some(missing)
}

/// Whether a folder holds a file, not counting hidden ones (OpenRAGE's own records).
fn has_files(dir: &Path, depth: usize) -> bool {
    let Ok(entries) = fs::read_dir(dir) else { return false };
    entries.flatten().any(|e| {
        if e.file_name().to_string_lossy().starts_with('.') {
            return false;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => depth < 8 && has_files(&e.path(), depth + 1),
            Ok(t) => t.is_file(),
            Err(_) => false,
        }
    })
}

/// Takes `file` out of a zip archive (from its top folder).
pub fn unpack(archive: &[u8], file: &str) -> Result<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).context("not a zip archive")?;
    let entry = zip.by_name(file).with_context(|| format!("no {file} in the archive"))?;
    let mut data = Vec::new();
    entry.take(MAX_BYTES + 1).read_to_end(&mut data).with_context(|| format!("unpacking {file}"))?;
    if data.len() as u64 > MAX_BYTES {
        bail!("{file} is too large");
    }
    if !data.starts_with(b"MZ") {
        bail!("{file} is not a Windows DLL");
    }
    Ok(data)
}

/// Puts downloaded files into the game folder as one step of the history, so that undo removes them. A file
/// that is there already is left alone. Returns the names of the files written.
pub fn install_files(game_dir: &Path, files: &[(&str, Vec<u8>)]) -> Result<Vec<String>> {
    let mods = crate::install::mods_dir_or_create(game_dir)?;
    let journal = Journal::new(&mods).grouped(Some("Mods folder loader"));
    let mut written = Vec::new();
    for (name, data) in files {
        if rage_rpf::vfs::find_case_insensitive(game_dir, name).is_some() {
            continue;
        }
        journal.write_file(true, name, data, &format!("{name} installed (loads the mods folder)"))?;
        written.push((*name).to_owned());
    }
    Ok(written)
}

/// Downloads what is missing and puts it into the game folder. `progress` gets the name of the file being
/// downloaded, the bytes received and the size, when known.
pub fn install(
    game_dir: &Path,
    missing: Missing,
    progress: &mut dyn FnMut(&str, u64, Option<u64>),
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for d in missing.downloads() {
        let archive = crate::setup::download_checked(d.url, d.sha256, MAX_BYTES, d.what, &mut |done, total| {
            progress(d.what, done, total)
        })
        .with_context(|| format!("it is also at {}", d.page))?;
        files.push((d.install_as, unpack(&archive, d.file)?));
    }
    install_files(game_dir, &files)
}

#[cfg(test)]
mod tests;
