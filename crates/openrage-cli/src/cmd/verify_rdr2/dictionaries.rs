//! The writer of RDR2 texture dictionaries checked against the game's own
//! (`openrage verify --rebuild`, `openrage rpf8 --textures --rebuild`).
//! Everything happens in memory.

use std::collections::HashMap;

use rage_formats::texture::{Dimension, Format, Texture};
use rage_formats::ytd::{Layout, TextureDictionary, parse_rdr2};
use rage_formats::ytd_rdr2;
use rage_formats::ytd_write::Edit;
use rage_resource::Resource;
use rage_rpf::rpf8::{Entry, Rpf8};

use super::Tally;

type Checked<T> = Result<T, String>;

/// Name of the texture the check adds.
const ADDED: &str = "openrage_verify_added";

/// Checks every dictionary right in `rpf` (not those in nested archives).
pub(super) fn check(rpf: &Rpf8, label: &str, tally: &mut Tally) {
    for (i, e) in rpf.entries().unwrap_or_default().iter().enumerate() {
        match check_entry(rpf, e) {
            Ok(Some(textures)) => {
                tally.dictionaries += 1;
                tally.textures += textures;
            }
            Ok(None) => {}
            Err(x) => tally.failed.push(format!("{label}/{}: {x}", rpf.entry_name(i))),
        }
    }
}

/// Writes a dictionary in every way and reads it back; returns its number of
/// textures. `None` if the entry is no dictionary in RDR2's own layout.
pub(crate) fn check_entry(rpf: &Rpf8, e: &Entry) -> Checked<Option<usize>> {
    if !e.is_resource || rage_rpf::rpf8::extension(e.ext_id, rpf.platform()).as_deref() != Some("ytd") {
        return Ok(None);
    }
    let res = rpf.read_resource(e).map_err(|x| x.to_string())?;
    let dict = read(&res)?;
    if dict.layout != Layout::Rdr2 {
        return Ok(None);
    }
    own_pixels(&res, &dict)?;
    changed_pixels(&res, &dict)?;
    written_anew(&dict)?;
    other_textures(&res, &dict)?;
    Ok(Some(dict.textures.len()))
}

fn read(res: &Resource) -> Checked<TextureDictionary> {
    let dict = parse_rdr2(res).map_err(|x| x.to_string())?;
    match dict.errors.first() {
        Some(x) => Err(x.clone()),
        None => Ok(dict),
    }
}

fn apply(res: &Resource, dict: &TextureDictionary, edits: &[Edit]) -> Checked<ytd_rdr2::Edited> {
    ytd_rdr2::apply(res, dict, edits).map_err(|x| x.to_string())
}

/// Writing the textures' own pixels must give the same resource back.
fn own_pixels(res: &Resource, dict: &TextureDictionary) -> Checked<()> {
    let same: Vec<Edit> = dict.textures.iter().cloned().map(Edit::Set).collect();
    let back = apply(res, dict, &same)?;
    if !back.in_place || back.resource.system != res.system || back.resource.graphics != res.graphics {
        return Err("writing the textures' own pixels changed the resource".into());
    }
    Ok(())
}

/// Changed pixels of the first texture must read back as written and leave the others alone.
fn changed_pixels(res: &Resource, dict: &TextureDictionary) -> Checked<()> {
    let Some(first) = dict.textures.first() else { return Ok(()) };
    let mut changed = first.clone();
    changed.data.iter_mut().enumerate().for_each(|(k, b)| *b = !*b ^ k as u8);
    let out = read(&apply(res, dict, &[Edit::Set(changed.clone())])?.resource)?;
    let want: Vec<&Texture> = std::iter::once(&changed).chain(&dict.textures[1..]).collect();
    compare(&out, &want).map_err(|x| format!("after changing pixels: {x}"))
}

/// Every texture must be as it should be, in whatever order.
fn compare(dict: &TextureDictionary, want: &[&Texture]) -> Checked<()> {
    if dict.textures.len() != want.len() {
        return Err(format!("{} textures instead of {}", dict.textures.len(), want.len()));
    }
    let shape = |t: &Texture| (t.format, t.width, t.height, t.depth, t.levels, t.dimension);
    let by_name: HashMap<&str, &Texture> = dict.textures.iter().map(|t| (t.name.as_str(), t)).collect();
    for want in want {
        let got = by_name.get(want.name.as_str()).ok_or_else(|| format!("{} is gone", want.name))?;
        if shape(got) != shape(want) || got.data != want.data {
            return Err(format!("{} reads back differently", want.name));
        }
    }
    Ok(())
}

/// The fields of a texture structure that are addresses, which a new layout changes.
const ADDRESSES: std::ops::Range<usize> = 0x28..0x40;

/// Written with a fresh layout, the textures must be the same, and so must
/// every field of their structures that is no address.
fn written_anew(dict: &TextureDictionary) -> Checked<()> {
    let back = read(&ytd_rdr2::rebuild(dict).map_err(|x| x.to_string())?)?;
    compare(&back, &dict.textures.iter().collect::<Vec<_>>()).map_err(|x| format!("written anew: {x}"))?;
    for ((a, b), t) in back.stored.iter().zip(&dict.stored).zip(&dict.textures) {
        let fields = |s: &[u8]| [&s[..ADDRESSES.start], &s[ADDRESSES.end..]].concat();
        if fields(&a.template) != fields(&b.template) {
            return Err(format!("written anew: the structure of {} differs", t.name));
        }
    }
    Ok(())
}

/// A texture of another size and format than `old`.
fn another(name: &str, old: Option<&Texture>) -> Texture {
    let (format, side) = match old {
        Some(t) if t.format == Format::BC1_UNORM => (Format::BC7_UNORM, if t.width == 64 { 128 } else { 64 }),
        Some(t) if t.width == 64 => (Format::BC1_UNORM, 128),
        _ => (Format::BC1_UNORM, 64),
    };
    let mut t = Texture {
        name: name.into(),
        width: side,
        height: side * 2,
        depth: 1,
        levels: 5,
        format,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: Vec::new(),
    };
    t.data = (0..t.expected_size().unwrap_or(0)).map(|k| (k * 7 + k / 256) as u8).collect();
    t
}

/// One texture of another size and format, one removed and one added at once:
/// those must read back as written, and the others unchanged.
fn other_textures(res: &Resource, dict: &TextureDictionary) -> Checked<()> {
    let added = another(ADDED, None);
    let mut edits = vec![Edit::Set(added.clone())];
    let mut want: Vec<Texture> = dict.textures.clone();
    if want.len() > 1
        && let Some(last) = want.pop()
    {
        edits.push(Edit::Remove(last.name));
    }
    if let Some(first) = want.first_mut() {
        *first = another(&first.name, Some(first));
        edits.push(Edit::Set(first.clone()));
    }
    want.push(added);
    let out = read(&apply(res, dict, &edits)?.resource)?;
    compare(&out, &want.iter().collect::<Vec<_>>()).map_err(|x| format!("after adding, removing and resizing: {x}"))
}
