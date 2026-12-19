//! Writes text tables (`.yldb`) from their text form, in memory, and checks
//! that they read back as written.

use std::collections::BTreeMap;

use openrage_app::texttable::{Kind, from_text};
use rage_formats::{gxt2, ldb};
use rage_resource::Resource;
use rage_rpf::rpf8::parse_resource_file;

type Strings = BTreeMap<u32, String>;

pub(crate) fn check(res: &Resource) -> Result<(), String> {
    let entries = ldb::parse(res).map_err(|e| e.to_string())?;
    let old: Strings = entries.iter().map(|e| (e.hash, e.text.clone())).collect();
    if old.len() != entries.len() {
        return Err("a label is there twice".into());
    }
    let (new, slots) = written(&old)?;
    if new.version != res.version || slots != slot_count(res) {
        return Err(format!("written with {slots} buckets, the game's file has {}", slot_count(res)));
    }
    let mut edited = old;
    edited.pop_first();
    if let Some(mut text) = edited.first_entry() {
        text.get_mut().push_str(" – é\nnew");
    }
    let label = (0..).find(|h| !edited.contains_key(h)).unwrap_or(0);
    edited.insert(label, "added".into());
    edited.insert(label ^ 0x8000_0000, String::new());
    written(&edited).map(|_| ()).map_err(|e| format!("edited: {e}"))
}

/// The table with these strings, written by way of the text form, and its bucket count.
fn written(strings: &Strings) -> Result<(Resource, u32), String> {
    let entries: Vec<_> = strings.iter().map(|(&hash, text)| gxt2::Entry { hash, text: text.clone() }).collect();
    let file = from_text(Kind::Yldb, &gxt2::to_oxt(&entries, |_| None)).map_err(|e| format!("{e:#}"))?;
    let res = parse_resource_file(&file).ok_or("the written file is no resource")?;
    let back = ldb::parse(&res).map_err(|e| e.to_string())?;
    if back.len() != strings.len() || !back.iter().all(|e| strings.get(&e.hash) == Some(&e.text)) {
        return Err("the written table reads back differently".into());
    }
    let slots = slot_count(&res);
    Ok((res, slots))
}

fn slot_count(res: &Resource) -> u32 {
    res.system.get(0x18..0x1C).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
