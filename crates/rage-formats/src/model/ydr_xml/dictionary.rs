//! Drawable dictionaries (`.ydd`: ped parts, clothing) from the
//! `RDR2DrawableDictionary` XML, whose `Drawables` are the `Item`s of
//! [`super::parse_drawable`] with a `Hash` each.
//!
//! Layout (measured on the game's dictionaries): root (0x40) with `0x08` the
//! pages info, `0x20` the name hashes (u32, ascending, the game searches
//! them), `0x30` the drawable pointers, and their count and capacity (u16) at
//! `0x28` and `0x38`. The drawables have no pages info of their own.

use rage_resource::{Resource, ResourceError};
use roxmltree::Document;

use super::Drawable;
use super::build::{Out, bad, name_hash, put_u16, put_u64, write_drawable};
use super::parse::{child, children, parse_drawable};

const ROOT_SIZE: usize = 0x40;

/// A drawable of a dictionary and the hash it is found by.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub hash: u32,
    pub drawable: Drawable,
}

/// The drawables an `RDR2DrawableDictionary` document describes. Without a
/// `Hash` a drawable is found by its name (without `.#dd`).
pub fn parse_ydd_xml(xml: &str) -> Result<Vec<Entry>, String> {
    let options = roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() };
    let document = Document::parse_with_options(xml, options).map_err(|e| format!("not an XML document: {e}"))?;
    let root = document.root_element();
    if !root.has_tag_name("RDR2DrawableDictionary") {
        return Err(format!("the root element is <{}>, not <RDR2DrawableDictionary>", root.tag_name().name()));
    }
    let list = child(root, "Drawables").ok_or("the dictionary has no <Drawables>")?;
    children(list, "Item")
        .map(|item| {
            let drawable = parse_drawable(item)?;
            let named = child(item, "Hash").and_then(|n| n.text()).map(str::trim).filter(|t| !t.is_empty());
            let name = named.unwrap_or_else(|| drawable.name.split('.').next().unwrap_or_default());
            if name.is_empty() {
                return Err("a drawable of the dictionary has neither a Hash nor a Name".into());
            }
            Ok(Entry { hash: name_hash(name), drawable })
        })
        .collect()
}

/// A Red Dead Redemption 2 `.ydd` (resource version 162) with `entries`.
pub fn build_ydd_rdr2(entries: &[Entry]) -> Result<Resource, ResourceError> {
    let mut ordered: Vec<&Entry> = entries.iter().collect();
    ordered.sort_by_key(|e| e.hash);
    if ordered.is_empty() || ordered.len() > 4096 {
        return Err(bad(format!("a dictionary holds 1 to 4096 drawables, not {}", ordered.len())));
    }
    if ordered.windows(2).any(|w| w[0].hash == w[1].hash) {
        return Err(bad("two drawables of the dictionary have the same hash"));
    }
    let n = ordered.len();
    let mut out = Out::new();
    let root = out.add(&[0u8; ROOT_SIZE]);
    let mut pointers = vec![0u8; (8 * n).next_multiple_of(16)];
    let mut hashes = vec![0u8; (4 * n).next_multiple_of(16)];
    for (i, e) in ordered.into_iter().enumerate() {
        let at = write_drawable(&mut out, &e.drawable)?;
        out.patch(at + 0x08, &0u64.to_le_bytes());
        put_u64(&mut pointers, i * 8, at);
        hashes[i * 4..i * 4 + 4].copy_from_slice(&e.hash.to_le_bytes());
    }
    let mut pages = vec![0u8; 0x30];
    pages[8] = 1;
    let mut data = vec![0u8; ROOT_SIZE];
    put_u64(&mut data, 0x08, out.add(&pages));
    put_u64(&mut data, 0x20, out.add(&hashes));
    put_u64(&mut data, 0x30, out.add(&pointers));
    for at in [0x28, 0x2A, 0x38, 0x3A] {
        put_u16(&mut data, at, n as u16);
    }
    out.patch(root, &data);
    Ok(out.finish())
}
