//! Changing Red Dead Redemption 2's texture dictionaries (`.ytd`), inside an
//! archive or already replaced in `lml/replace`.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use rage_formats::ytd_rdr2;
use rage_formats::ytd_write::{Edit, EditResult};
use rage_resource::Resource;

/// A dictionary in an archive, as entry `i` of `rpf`.
pub(crate) fn edit_packed(rpf: Arc<rage_rpf::Rpf8>, i: usize, vpath: &str, edits: &[Edit]) -> Result<EditResult> {
    let entry = rpf.entries().and_then(|e| e.get(i)).with_context(|| format!("{vpath} not found"))?.clone();
    edit_file(&rpf.resource_file(&entry)?, edits)?.with_context(|| format!("{vpath} is not a resource"))
}

/// A dictionary already replaced in `lml/replace` (an `RSC8` file); `None`
/// when there is no file at `path` or it is not one.
pub(crate) fn edit_replaced(path: &Path, edits: &[Edit]) -> Result<Option<EditResult>> {
    match std::fs::read(path) {
        Ok(file) => edit_file(&file, edits),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Changes the dictionary in an `RSC8` file; `None` when `file` is not one.
fn edit_file(file: &[u8], edits: &[Edit]) -> Result<Option<EditResult>> {
    let Some(res) = rage_rpf::rpf8::parse_resource_file(file) else { return Ok(None) };
    let dict = rage_formats::ytd::parse_rdr2(&res).context("reading the texture dictionary")?;
    let edited = ytd_rdr2::apply(&res, &dict, edits)?;
    Ok(Some(EditResult {
        file: with_pages(file, &edited.resource),
        in_place: edited.in_place,
        replaced: edited.replaced,
        added: edited.added,
        removed: edited.removed,
    }))
}

/// The `RSC8` file `file` with the pages of `res` instead of its own: the
/// header says their sizes, all else in it (the version among it) stays.
pub fn with_pages(file: &[u8], res: &Resource) -> Vec<u8> {
    let mut out = file[..8].to_vec();
    for (at, pages) in [(8, &res.system), (12, &res.graphics)] {
        let old = u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
        // The lowest four bits are half of the version; sizes are multiples of 16.
        let size = pages.len().next_multiple_of(16) as u32;
        out.extend((size | (old & 0xF)).to_le_bytes());
    }
    for pages in [&res.system, &res.graphics] {
        out.extend(pages);
        out.resize(out.len().next_multiple_of(16), 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use rage_formats::texture::{Dimension, Format, Texture};
    use rage_rpf::rpf8::{RSC8_MAGIC, parse_resource_file};

    use super::*;

    fn texture(name: &str, side: u32) -> Texture {
        let data = vec![side as u8; (side * side / 2) as usize];
        Texture {
            name: name.into(),
            width: side,
            height: side,
            depth: 1,
            levels: 1,
            format: Format::BC1_UNORM,
            dimension: Dimension::Texture2D,
            usage: 0,
            data,
        }
    }

    /// An `RSC8` file of version 2 with these textures.
    fn file(textures: &[Texture]) -> Vec<u8> {
        let head = [RSC8_MAGIC, 0x1F02, 0, 2].map(u32::to_le_bytes).concat();
        with_pages(&head, &ytd_rdr2::create(textures).unwrap())
    }

    fn names(file: &[u8]) -> Vec<(String, u32)> {
        let dict = rage_formats::ytd::parse_rdr2(&parse_resource_file(file).unwrap()).unwrap();
        assert!(dict.errors.is_empty(), "{:?}", dict.errors);
        let mut out: Vec<_> = dict.textures.iter().map(|t| (t.name.clone(), t.width)).collect();
        out.sort();
        out
    }

    #[test]
    fn a_changed_dictionary_is_a_file_with_the_new_sizes() {
        let old = file(&[texture("a", 64), texture("b", 64)]);
        let edits = [Edit::Set(texture("a", 512)), Edit::Set(texture("c", 32)), Edit::Remove("B".into())];
        let new = edit_file(&old, &edits).unwrap().unwrap();
        assert_eq!((new.in_place, new.replaced, new.added, new.removed), (false, 1, 1, 1));
        assert_eq!(new.file[..8], old[..8]);
        assert_eq!(names(&new.file), [("a".to_string(), 512), ("c".to_string(), 32)]);
        let res = parse_resource_file(&new.file).unwrap();
        assert_eq!(res.version, 2);
        assert_eq!(new.file.len(), 16 + res.system.len() + res.graphics.len());
    }

    #[test]
    fn a_replacement_of_the_same_shape_keeps_the_header() {
        let old = file(&[texture("a", 64)]);
        let mut t = texture("a", 64);
        t.data.fill(9);
        let new = edit_file(&old, &[Edit::Set(t)]).unwrap().unwrap();
        assert!(new.in_place);
        assert_eq!((new.file.len(), &new.file[..16]), (old.len(), &old[..16]));
        assert_ne!(new.file, old);
    }

    #[test]
    fn a_file_that_is_no_resource_is_told_apart_from_a_broken_dictionary() {
        assert!(edit_file(b"hello", &[]).unwrap().is_none());
        assert!(edit_replaced(Path::new("this-file-does-not-exist.ytd"), &[]).unwrap().is_none());
        // A file that is there but cannot be read is an error, not "no file".
        // (Windows does not report reading a folder as such an error.)
        if cfg!(unix) {
            let err = edit_replaced(Path::new(env!("CARGO_MANIFEST_DIR")), &[]).unwrap_err();
            assert!(err.to_string().starts_with("reading "), "{err}");
        }
        let broken = with_pages(
            &[RSC8_MAGIC, 0x1F02, 0, 2].map(u32::to_le_bytes).concat(),
            &Resource { version: 2, system: Vec::new(), graphics: Vec::new() },
        );
        let err = edit_file(&broken, &[]).unwrap_err();
        assert!(err.to_string().starts_with("reading the texture dictionary"), "{err}");
    }
}
