//! Loading audio containers (`.awc`) as the game sees them.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rage_crypto::GtaVKeys;
use rage_formats::awc::Awc;
use rage_rpf::vfs::Node;

pub mod replace;

pub fn is_audio(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".awc")
}

/// Reads a file of the game as it sees it (mods included).
pub fn read(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str) -> Result<Vec<u8>> {
    let (node, _) = rage_mods::resolve(game_dir, vpath, keys)?;
    Ok(match node {
        Node::ArchiveFile(rpf, id) => rpf.read(id)?,
        Node::PlainFile(p) => std::fs::read(p)?,
        Node::Rpf9File(rpf, i) => rpf.read_at(i)?,
        _ => bail!("{vpath} is not a file"),
    })
}

/// Reads and decrypts an `.awc` (mods included).
pub fn load(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str) -> Result<Awc> {
    parse(read(game_dir, keys.clone(), vpath)?, keys.as_deref())
}

pub fn parse(data: Vec<u8>, keys: Option<&GtaVKeys>) -> Result<Awc> {
    let decrypt = |buf: &mut [u8]| {
        if let Some(k) = keys {
            k.decrypt_awc(buf);
        }
    };
    let has_key = keys.is_some_and(|k| k.awc_key.is_some());
    let decrypt: Option<rage_formats::awc::Decrypt> = if has_key { Some(&decrypt) } else { None };
    Ok(Awc::parse(data, decrypt)?)
}

/// The openFormats files of a GTA V container (`name`: its file name): its folder of WAVs and clips, and the `.oac`
/// last. Written with [`crate::openformats::write_files`].
pub fn export_oac(awc: &Awc, name: &str) -> Result<Vec<rage_formats::openformats::ExportedFile>> {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    rage_formats::oac::export_awc(awc, stem).with_context(|| format!("cannot export {name} to openFormats"))
}
