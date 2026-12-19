//! Writing Red Dead Redemption 2's text tables (`.yldb`); see [`ldb`](crate::ldb)
//! for the layout.
//!
//! Measured on 5,787 tables: the file is one system segment, every part starts
//! at a multiple of 16, a label is in the bucket of its hash modulo the bucket
//! count, and that count is the first of a fixed list that is larger than the
//! number of strings. Byte `0x27` of the root is 1. The order in a bucket does
//! not matter (the game's files have every order).

use std::collections::HashSet;

use rage_resource::{Resource, ResourceError};

use crate::gxt2::Entry;

/// The resource version of text tables.
pub const VERSION: u32 = 5;
const ROOT_SIZE: usize = 0x30;
const NODE_SIZE: usize = 24;
const VALUE_SIZE: usize = 32;
/// The bucket counts the game's files have.
const SLOTS: [u32; 15] = [11, 29, 53, 103, 211, 409, 647, 821, 1031, 1291, 4099, 6521, 10331, 26017, 65537];
/// Segments larger than this are made of pages of this size (the last may be smaller).
const PAGE: usize = 0x1_0000;

/// The bucket count for `n` strings. The largest known count is kept for
/// larger tables; their buckets hold more strings then.
fn slots(n: usize) -> u32 {
    SLOTS.into_iter().find(|s| *s as usize > n).unwrap_or(SLOTS[SLOTS.len() - 1])
}

fn invalid(message: String) -> ResourceError {
    ResourceError::Format(message)
}

/// Adds `bytes` at the next multiple of 16; returns their address.
fn add(out: &mut Vec<u8>, bytes: &[u8]) -> u64 {
    out.resize(out.len().next_multiple_of(16), 0);
    let at = Resource::ROOT + out.len() as u64;
    out.extend_from_slice(bytes);
    at
}

/// A table with these strings. Labels must differ, and no string may hold a
/// NUL, which ends strings in the file.
pub fn write(entries: &[Entry]) -> Result<Resource, ResourceError> {
    let mut seen = HashSet::new();
    for e in entries {
        if !seen.insert(e.hash) {
            return Err(invalid(format!("the label 0x{:08X} is there twice", e.hash)));
        }
        if e.text.contains('\0') {
            return Err(invalid(format!("the text of 0x{:08X} holds a NUL character", e.hash)));
        }
    }
    let count = slots(entries.len());
    let mut out = vec![0; ROOT_SIZE];
    let mut buckets = vec![0u64; count as usize];
    let table = add(&mut out, &vec![0; buckets.len() * 8]);
    for e in entries {
        let text = add(&mut out, &[e.text.as_bytes(), &[0]].concat());
        let mut value = [0; VALUE_SIZE];
        value[0x10..0x18].copy_from_slice(&text.to_le_bytes());
        value[0x18..0x1C].copy_from_slice(&(e.text.len() as u32 + 1).to_le_bytes());
        let value = add(&mut out, &value);
        let bucket = &mut buckets[(e.hash % count) as usize];
        let mut node = [0; NODE_SIZE];
        node[..4].copy_from_slice(&e.hash.to_le_bytes());
        node[8..16].copy_from_slice(&value.to_le_bytes());
        node[16..].copy_from_slice(&bucket.to_le_bytes());
        *bucket = add(&mut out, &node);
    }
    let mut pages = [0; 16];
    let size = out.len().next_multiple_of(16) + pages.len();
    pages[8] = if size < PAGE || size.is_multiple_of(PAGE) { 1 } else { 2 };
    let pages = add(&mut out, &pages);

    let at = (table - Resource::ROOT) as usize;
    for (slot, node) in out[at..].as_chunks_mut::<8>().0.iter_mut().zip(&buckets) {
        *slot = node.to_le_bytes();
    }
    for (at, pointer) in [(0x08, pages), (0x10, table)] {
        out[at..at + 8].copy_from_slice(&pointer.to_le_bytes());
    }
    out[0x18..0x1C].copy_from_slice(&count.to_le_bytes());
    out[0x20..0x24].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    out[0x27] = 1;
    Ok(Resource { version: VERSION, system: out, graphics: Vec::new() })
}

#[cfg(test)]
mod tests {
    use rage_core::bytes::LeRead;

    use super::*;
    use crate::ldb;

    fn entries(n: u32) -> Vec<Entry> {
        (0..n).map(|i| Entry { hash: i * 11, text: format!("Text {i} ~z~ Grüße") }).collect()
    }

    #[test]
    fn a_table_reads_back_as_written() {
        for n in [0, 1, 10, 11, 5000] {
            let res = write(&entries(n)).unwrap();
            assert_eq!(ldb::parse(&res).unwrap(), entries(n));
            assert_eq!(res.system.len() % 16, 0);
            let pages = (res.system.as_slice().u64_at(8).unwrap() - Resource::ROOT) as usize;
            assert_eq!(res.system[pages + 8], if n == 5000 { 2 } else { 1 });
        }
        let empty = [Entry { hash: 3, text: String::new() }];
        assert_eq!(ldb::parse(&write(&empty).unwrap()).unwrap(), empty);
    }

    #[test]
    fn the_bucket_count_is_the_first_above_the_number_of_strings() {
        let counts = [0, 10, 11, 28, 999, 3467, 21733, 99999].map(slots);
        assert_eq!(counts, [11, 11, 29, 29, 1031, 4099, 26017, 65537]);
        assert_eq!(write(&entries(11)).unwrap().system.as_slice().u32_at(0x18), Some(29));
    }

    #[test]
    fn labels_twice_and_nul_characters_are_refused() {
        let entry = |text: &str| Entry { hash: 7, text: text.into() };
        assert!(
            write(&[entry("a"), entry("b")]).map(|_| ()).unwrap_err().to_string().contains("0x00000007 is there twice")
        );
        assert!(write(&[entry("a\0b")]).map(|_| ()).unwrap_err().to_string().contains("NUL"));
    }
}
