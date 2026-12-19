//! Editing a GTA IV image archive (`.img`, IMG3) in place.
//!
//! Like [`crate::rpf7::editor`] for RPF7: new and changed entries are appended at
//! the end (2048-byte blocks), and the table of contents after the 20-byte
//! header is rewritten — unencrypted, as in the few plain archives the game
//! ships. When the new table no longer fits in front of the first data block,
//! the entries in its way are copied to the end as well. Data of replaced or
//! removed entries stays as unreferenced space.
//!
//! Every commit returns a [`Backup`] of the overwritten start region and the
//! old length, taken before anything is written.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use rage_core::io::read_exact_at;
use rage_crypto::Gta4Key;

use super::commit::{corrupt, keeping_backup, open_for_edit, padded_len, read_backup, write_padded};
use crate::word;
use crate::{Backup, CommitStats, RpfError};

const MAGIC: u32 = 0xA94E_2A52;
const BLOCK: u64 = 2048;
const HEADER: u64 = 20;
/// Set in the size field of resources (it then holds the resource's flags).
const RESOURCE_SIZE: u32 = 0xC000_0000;
/// Set in the padding field of every resource in the game's own archives and of
/// no plain file. Without it the game refuses the resource ("Invalid resource detected").
const RESOURCE_PAD: u16 = 0x2000;

/// One change to an image archive. Names are matched ignoring ASCII case.
#[derive(Debug, Clone)]
pub enum ImgEdit {
    /// Adds or replaces an entry. Data starting with `RSC\x05` is stored as a
    /// resource (its type and flags taken from the header), anything else as a
    /// plain file.
    Set {
        name: String,
        data: Vec<u8>,
    },
    Remove {
        name: String,
    },
    Rename {
        from: String,
        to: String,
    },
}

#[derive(Debug, Clone)]
struct Item {
    name: String,
    size: u32,
    kind: u32,
    /// Block where the data starts; `None` for data not written yet.
    block: Option<u32>,
    blocks: u16,
    pad: u16,
    data: Option<Vec<u8>>,
}

/// Reads the table of contents (decrypting it if needed).
fn read_items(file: &File, path: &Path, key: Option<&Gta4Key>) -> Result<(Vec<Item>, u64), RpfError> {
    let (head, encrypted) = read_head(file, path, key)?;
    let count = word(&head, 8) as usize;
    let toc_len = word(&head, 12) as usize;
    if toc_len < count * 16 || toc_len > 64 << 20 {
        return Err(corrupt(path, format!("{count} entries in a {toc_len}-byte table")));
    }
    let mut toc = vec![0u8; toc_len];
    read_exact_at(file, &mut toc, HEADER)?;
    if encrypted {
        key.expect("checked").decrypt(&mut toc);
    }
    Ok((parse_items(&toc, count, path)?, HEADER + toc_len as u64))
}

/// The header, decrypted if it is; and whether it is.
fn read_head(file: &File, path: &Path, key: Option<&Gta4Key>) -> Result<([u8; 20], bool), RpfError> {
    let mut head = [0u8; 20];
    read_exact_at(file, &mut head, 0)?;
    let encrypted = word(&head, 0) != MAGIC;
    if encrypted {
        let key = key.ok_or_else(|| RpfError::KeysRequired(path.display().to_string()))?;
        key.decrypt(&mut head[..16]);
        if word(&head, 0) != MAGIC {
            return Err(corrupt(path, "not an IMG3 archive"));
        }
    }
    Ok((head, encrypted))
}

/// The `count` entries of a decrypted table, names after them.
fn parse_items(toc: &[u8], count: usize, path: &Path) -> Result<Vec<Item>, RpfError> {
    let mut names = toc[count * 16..].split(|b| *b == 0);
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let e = &toc[i * 16..i * 16 + 16];
        let name = names.next().ok_or_else(|| corrupt(path, "names are missing"))?;
        items.push(Item {
            name: String::from_utf8_lossy(name).into_owned(),
            size: word(e, 0),
            kind: word(e, 4),
            block: Some(word(e, 8)),
            blocks: u16::from_le_bytes([e[12], e[13]]),
            pad: u16::from_le_bytes([e[14], e[15]]),
            data: None,
        });
    }
    Ok(items)
}

/// An entry for new data. Extracted resources still have the padding to whole
/// blocks behind them; it goes, as the entry says how much there is.
fn item_for(name: &str, mut data: Vec<u8>) -> Result<Item, RpfError> {
    if let Some(len) = resource_len(&data) {
        data.truncate(len);
    }
    let blocks = (data.len() as u64).div_ceil(BLOCK);
    if blocks > u16::MAX as u64 {
        return Err(RpfError::BadPath(
            format!("{name}: {} bytes is too large for an image archive", data.len()).into(),
        ));
    }
    let pad = (blocks * BLOCK - data.len() as u64) as u16;
    let (size, kind, pad) = match data.get(0..12) {
        Some(h) if &h[0..4] == b"RSC\x05" => (word(h, 8) | RESOURCE_SIZE, word(h, 4), pad | RESOURCE_PAD),
        _ => (data.len() as u32, 0, pad),
    };
    Ok(Item { name: name.to_owned(), size, kind, block: None, blocks: blocks as u16, pad, data: Some(data) })
}

fn table(items: &[Item]) -> Vec<u8> {
    let mut out = Vec::with_capacity(items.len() * 16);
    for it in items {
        out.extend(it.size.to_le_bytes());
        out.extend(it.kind.to_le_bytes());
        out.extend(it.block.unwrap_or(0).to_le_bytes());
        out.extend(it.blocks.to_le_bytes());
        out.extend(it.pad.to_le_bytes());
    }
    for it in items {
        out.extend(it.name.as_bytes());
        out.push(0);
    }
    out
}

/// Applies `edits` to the archive at `path`. `key` is needed when its table
/// is encrypted (it is written back unencrypted). `before` receives the
/// backup before anything is written (to record it for undo); an error there
/// leaves the archive untouched.
pub fn commit_img_with(
    path: &Path,
    key: Option<&Gta4Key>,
    edits: &[ImgEdit],
    before: &mut dyn FnMut(&Backup) -> Result<(), RpfError>,
) -> Result<CommitStats, RpfError> {
    let (mut file, old_len) = open_for_edit(path)?;
    let (mut items, old_toc_end) = read_items(&file, path, key)?;
    // Archives edited by OpenRAGE 0.8 and older lack the bit: the next edit repairs them.
    for it in items.iter_mut().filter(|i| i.size & RESOURCE_SIZE == RESOURCE_SIZE) {
        it.pad |= RESOURCE_PAD;
    }
    for edit in edits {
        apply_edit(&mut items, edit)?;
    }
    let mut stats = CommitStats { changed: !edits.is_empty(), ..Default::default() };
    let backup = place_items(&file, &mut items, old_len, old_toc_end, &mut stats)?;
    before(&backup)?;
    stats.appended = write_new_data(&mut file, &mut items)?;
    write_header_and_table(&mut file, &items, backup.new_len)?;
    stats.new_len = backup.new_len;
    Ok(stats)
}

/// Makes room for the table (entries starting before its end move to the end), places the new data and
/// reads the start region that the write will overwrite.
fn place_items(
    file: &File,
    items: &mut [Item],
    old_len: u64,
    old_toc_end: u64,
    stats: &mut CommitStats,
) -> Result<Backup, RpfError> {
    stats.relocated = relocate_in_the_way(file, items)?;
    let new_toc_end = HEADER + table(items).len() as u64;
    let end = place_new_data(items, old_len.max(new_toc_end));
    let new_len = end.max(new_toc_end);
    // Back up the start region before writing anything.
    let region_len = old_toc_end.max(new_toc_end).min(old_len);
    read_backup(file, old_len, new_len, region_len)
}

fn find_item(items: &[Item], name: &str) -> Option<usize> {
    items.iter().position(|i| i.name.eq_ignore_ascii_case(name))
}

fn apply_edit(items: &mut Vec<Item>, edit: &ImgEdit) -> Result<(), RpfError> {
    match edit {
        ImgEdit::Set { name, data } => {
            let new = item_for(name, data.clone())?;
            match find_item(items, name) {
                Some(i) => items[i] = Item { name: items[i].name.clone(), ..new },
                None => items.push(new),
            }
        }
        ImgEdit::Remove { name } => {
            let i = find_item(items, name).ok_or_else(|| RpfError::NotFound(name.clone()))?;
            items.remove(i);
        }
        ImgEdit::Rename { from, to } => {
            if find_item(items, to).is_some() {
                return Err(RpfError::BadPath(format!("{to} already exists").into()));
            }
            let i = find_item(items, from).ok_or_else(|| RpfError::NotFound(from.clone()))?;
            items[i].name = to.clone();
        }
    }
    Ok(())
}

/// Reads the data of every entry that starts before the end of the table and unplaces it; returns how many.
fn relocate_in_the_way(file: &File, items: &mut [Item]) -> Result<usize, RpfError> {
    let mut relocated = 0;
    loop {
        let toc_end = HEADER + table(items).len() as u64;
        let in_the_way = items.iter().position(|i| i.block.is_some_and(|b| (b as u64) * BLOCK < toc_end));
        let Some(i) = in_the_way else { break };
        let len = items[i].blocks as u64 * BLOCK;
        let mut data = vec![0u8; len as usize];
        read_exact_at(file, &mut data, items[i].block.expect("placed") as u64 * BLOCK)?;
        items[i].data = Some(data);
        items[i].block = None;
        relocated += 1;
    }
    Ok(relocated)
}

/// New data goes at block boundaries behind both the old data and the new table; returns the end.
fn place_new_data(items: &mut [Item], start: u64) -> u64 {
    let mut end = start.div_ceil(BLOCK) * BLOCK;
    for it in items.iter_mut().filter(|i| i.data.is_some()) {
        let padded = padded_len(it.data.as_ref().expect("filtered").len());
        it.block = Some((end / BLOCK) as u32);
        end += padded;
    }
    end
}

/// Writes the data of all placed entries, padded to whole blocks; returns the bytes written.
fn write_new_data(file: &mut File, items: &mut [Item]) -> Result<u64, RpfError> {
    let mut appended = 0;
    for it in items.iter_mut().filter(|i| i.data.is_some()) {
        let data = it.data.take().expect("filtered");
        appended += write_padded(file, it.block.expect("placed") as u64 * BLOCK, &data)?;
    }
    Ok(appended)
}

/// Writes the header and the table of contents, then cuts or extends the file to `new_len`.
fn write_header_and_table(file: &mut File, items: &[Item], new_len: u64) -> Result<(), RpfError> {
    let toc = table(items);
    let mut head = Vec::with_capacity(HEADER as usize);
    head.extend(MAGIC.to_le_bytes());
    head.extend(3u32.to_le_bytes());
    head.extend((items.len() as u32).to_le_bytes());
    head.extend((toc.len() as u32).to_le_bytes());
    head.extend(16u16.to_le_bytes());
    head.extend(0xE9u16.to_le_bytes());
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&head)?;
    file.write_all(&toc)?;
    file.set_len(new_len)?;
    file.sync_all()?;
    Ok(())
}

/// Like [`commit_img_with`], returning the backup.
pub fn commit_img(path: &Path, key: Option<&Gta4Key>, edits: &[ImgEdit]) -> Result<(Backup, CommitStats), RpfError> {
    keeping_backup(|before| commit_img_with(path, key, edits, before))
}

/// Larger resources are not unpacked to find their end (none of the game's is near it).
const MAX_RESOURCE: usize = 1 << 28;

/// Bytes of a stored resource without the padding behind it.
fn resource_len(data: &[u8]) -> Option<usize> {
    let (_, flags) = rage_resource::rsc5_header(data)?;
    let (system, graphics) = rage_resource::rsc5_sizes(flags);
    if system + graphics > MAX_RESOURCE {
        return None;
    }
    let mut inflate = flate2::Decompress::new(true);
    let mut out = vec![0u8; system + graphics + 1];
    let status = inflate.decompress(&data[12..], &mut out, flate2::FlushDecompress::Finish).ok()?;
    (status == flate2::Status::StreamEnd).then_some(12 + inflate.total_in() as usize)
}

/// The table entry this editor writes for each entry's data, compared with the
/// stored one (used to check the writer against the game's archives). Returns the
/// number of entries and the names of those that differ.
pub fn check_table(path: &Path, key: Option<&Gta4Key>) -> Result<(usize, Vec<String>), RpfError> {
    let file = File::open(path)?;
    let (items, _) = read_items(&file, path, key)?;
    let mut differ = Vec::new();
    for it in &items {
        let mut data = vec![0u8; it.blocks as usize * BLOCK as usize];
        read_exact_at(&file, &mut data, it.block.expect("stored") as u64 * BLOCK)?;
        let resource = it.size & RESOURCE_SIZE == RESOURCE_SIZE;
        let len = if resource { resource_len(&data) } else { Some(it.size as usize) };
        let written = len.filter(|l| *l <= data.len()).and_then(|l| item_for(&it.name, data[..l].to_vec()).ok());
        // The kind of other files is whatever was in the memory of the game's tool.
        let fields = |i: &Item| (i.size, if resource { i.kind } else { 0 }, i.blocks, i.pad);
        if written.is_none_or(|w| fields(&w) != fields(it)) {
            differ.push(it.name.clone());
        }
    }
    Ok((items.len(), differ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gta4Archive;

    fn plain_img(path: &Path) {
        let names = b"a.txt\0";
        let mut out = Vec::new();
        for w in [MAGIC, 3, 1, (16 + names.len()) as u32] {
            out.extend(w.to_le_bytes());
        }
        out.extend(16u16.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        for w in [3u32, 0, 1] {
            out.extend(w.to_le_bytes());
        }
        out.extend(1u16.to_le_bytes());
        out.extend(2045u16.to_le_bytes());
        out.extend(names);
        out.resize(2048, 0);
        out.extend(b"abc");
        out.resize(4096, 0);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn edits_and_undoes() {
        let dir = std::env::temp_dir().join(format!("openrage-imgedit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.img");
        plain_img(&path);
        let original = std::fs::read(&path).unwrap();
        // Many new entries: the table outgrows the first block, so a.txt moves.
        let mut edits: Vec<ImgEdit> =
            (0..200).map(|i| ImgEdit::Set { name: format!("file_{i:03}.dat"), data: vec![i as u8; 10] }).collect();
        edits.push(ImgEdit::Set { name: "thing.wdr".into(), data: b"RSC\x05\x6e\0\0\0\x10\x00\x0c\xd8zz".to_vec() });
        edits.push(ImgEdit::Rename { from: "A.TXT".into(), to: "b.txt".into() });
        let (backup, stats) = commit_img(&path, None, &edits).unwrap();
        assert_eq!(stats.relocated, 1);
        let a = Gta4Archive::open(&path, None).unwrap();
        assert_eq!(a.len(), 203);
        let b = a.find_child(Gta4Archive::ROOT, "b.txt").unwrap();
        assert_eq!(a.read(b).unwrap(), b"abc");
        let f = a.find_child(Gta4Archive::ROOT, "file_150.dat").unwrap();
        assert_eq!(a.read(f).unwrap(), vec![150u8; 10]);
        let r = a.find_child(Gta4Archive::ROOT, "thing.wdr").unwrap();
        assert_eq!(a.entry(r).resource_type(), Some(110));
        drop(a);
        let (backup2, _) = commit_img(&path, None, &[ImgEdit::Remove { name: "b.txt".into() }]).unwrap();
        assert!(Gta4Archive::open(&path, None).unwrap().find_child(Gta4Archive::ROOT, "b.txt").is_none());
        backup2.restore(&path).unwrap();
        backup.restore(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
