//! Writing RPF7 archives and editing them in place: the limits and the error cases.

mod common;

use std::sync::Arc;

use common::{Item, Scratch, encrypt_toc_aes, fake_keys, file, flat};
use rage_resource::builder::{Builder, Segment};
use rage_rpf::{
    ArchiveEditor, ArchiveWriter, Encryption, EntryKind, RawEntry, Rpf7, RpfError, entry_for, file_entry,
    resource_entry,
};

fn rsc7(version: u32) -> Vec<u8> {
    let mut b = Builder::new();
    b.add(Segment::System, vec![1u8; 32]);
    b.build(version).unwrap()
}

fn reopen(s: &Scratch, bytes: &[u8]) -> Rpf7 {
    s.open("out.rpf", bytes).unwrap()
}

fn error_text(r: Result<impl Sized, RpfError>) -> String {
    r.err().expect("an error").to_string()
}

#[test]
fn archives_sounds_and_videos_are_stored_and_other_files_are_deflated_when_that_is_smaller() {
    let RawEntry::Binary { compressed, data, size, encrypted } = file_entry("a.txt", b"abc".repeat(200)).unwrap()
    else {
        panic!()
    };
    assert!(compressed && !encrypted && data.len() < 600 && size == 600);
    let RawEntry::Binary { compressed, data, .. } = file_entry("tiny.txt", b"ab".to_vec()).unwrap() else { panic!() };
    assert!(!compressed, "a file that does not shrink stays as it is");
    assert_eq!(data, b"ab");
    for name in ["N.RPF", "sfx/boar_near.awc", "movies/Intro.BIK"] {
        let RawEntry::Binary { compressed, data, size, .. } = file_entry(name, b"abc".repeat(200)).unwrap() else {
            panic!()
        };
        assert!(!compressed && data.len() == 600 && size == 600, "{name} is never compressed");
    }
}

#[test]
fn resources_need_a_header_and_scripts_are_refused() {
    let rsc = rsc7(0x10);
    let RawEntry::Resource { system_flags, graphics_flags, data } = resource_entry("a.ydr", rsc.clone()).unwrap()
    else {
        panic!()
    };
    assert_eq!(system_flags, u32::from_le_bytes(rsc[8..12].try_into().unwrap()));
    assert_eq!(graphics_flags, u32::from_le_bytes(rsc[12..16].try_into().unwrap()));
    assert_eq!(data, rsc);
    assert!(error_text(resource_entry("a.ydr", b"RSC7".to_vec())).contains("is not an RSC7 resource"));
    assert!(error_text(resource_entry("a.ydr", vec![0; 32])).contains("is not an RSC7 resource"));
    assert!(error_text(resource_entry("x.YSC", rsc)).contains("adding decrypted scripts is not supported"));
}

#[test]
fn a_file_starting_with_rsc7_becomes_a_resource() {
    assert!(matches!(entry_for("a.ydr", rsc7(1)).unwrap(), RawEntry::Resource { .. }));
    assert!(matches!(entry_for("a.txt", b"plain".to_vec()).unwrap(), RawEntry::Binary { .. }));
    assert!(entry_for("a.ysc", rsc7(1)).is_err());
}

#[test]
fn the_writer_counts_its_entries_and_removes_whole_folders() {
    let mut w = ArchiveWriter::new();
    assert!(w.is_empty());
    for p in ["a/one.txt", "a/two.txt", "a/deep/three.txt", "ab.txt", "b.txt"] {
        w.add_file(p, vec![1, 2, 3]).unwrap();
    }
    assert_eq!(w.len(), 5);
    assert_eq!(w.remove("A"), 3, "a folder takes everything below it, but not 'ab.txt'");
    assert_eq!(w.remove("a"), 0);
    assert_eq!(w.remove("b.txt"), 1);
    assert_eq!(w.len(), 1);
}

#[test]
fn paths_are_normalised_and_replaced_regardless_of_case() {
    let s = Scratch::new();
    let mut w = ArchiveWriter::new();
    w.add_file("\\Data\\File.TXT", b"first".to_vec()).unwrap();
    w.add_file("/data/file.txt/", b"second".to_vec()).unwrap();
    assert_eq!(w.len(), 1);
    let rpf = reopen(&s, &w.build().unwrap());
    let data = rpf.find_child(Rpf7::ROOT, "data").unwrap();
    let id = rpf.find_child(data, "file.txt").unwrap();
    assert_eq!(rpf.read(id).unwrap(), b"second");
    assert_eq!(rpf.entry(id).name, "data/file.txt".rsplit('/').next().unwrap());
}

#[test]
fn write_to_returns_the_number_of_bytes_written() {
    let mut w = ArchiveWriter::new();
    w.add_file("a.txt", b"hello".to_vec()).unwrap();
    let mut out = Vec::new();
    let written = w.write_to(&mut out).unwrap();
    assert_eq!(written, out.len() as u64);
    assert_eq!(out, w.build().unwrap());
    assert_eq!(out.len() % 512, 0, "everything is padded to whole blocks");
}

#[test]
fn an_empty_writer_makes_an_archive_with_only_the_root() {
    let s = Scratch::new();
    let rpf = reopen(&s, &ArchiveWriter::new().build().unwrap());
    assert_eq!(rpf.entries().len(), 1);
    assert_eq!(rpf.encryption(), Encryption::Open);
}

#[test]
fn a_path_cannot_be_both_a_file_and_a_folder() {
    let mut w = ArchiveWriter::new();
    w.add_file("a", b"x".to_vec()).unwrap();
    w.add_file("a/b.txt", b"y".to_vec()).unwrap();
    assert!(error_text(w.build()).contains("lies below a file"));
}

#[test]
fn the_name_table_is_limited_to_64_kib() {
    let mut w = ArchiveWriter::new();
    for i in 0..400 {
        w.add_file(&format!("{}{i}.txt", "n".repeat(200)), vec![1]).unwrap();
    }
    assert!(error_text(w.build()).contains("name table exceeds 64 KiB"));
    let mut w = ArchiveWriter::new();
    for i in 0..300 {
        w.add_file(&format!("{}{i}.txt", "n".repeat(100)), vec![1]).unwrap();
    }
    assert!(w.build().is_ok());
}

#[test]
fn a_stored_size_over_24_bits_is_refused() {
    let mut w = ArchiveWriter::new();
    let entry = RawEntry::Binary { data: vec![0; 0x100_0000], compressed: true, size: 0x100_0000, encrypted: false };
    w.add_raw("big.bin", entry);
    assert!(error_text(w.build()).contains("big.bin: compressed size too large"));
}

#[test]
fn a_resource_shorter_than_its_header_is_refused() {
    let mut w = ArchiveWriter::new();
    w.add_raw("r.ydr", RawEntry::Resource { data: vec![0; 8], system_flags: 0, graphics_flags: 0 });
    assert!(error_text(w.build()).contains("r.ydr: resource too short"));
}

#[test]
fn a_resource_of_16_mib_or_more_keeps_its_size_in_the_header() {
    let s = Scratch::new();
    let mut data = vec![0u8; 0x0100_0010];
    data[..4].copy_from_slice(b"RSC7");
    let mut w = ArchiveWriter::new();
    w.add_raw("big.ydr", RawEntry::Resource { data, system_flags: 0x2000_0001, graphics_flags: 0x3000_0001 });
    let rpf = reopen(&s, &w.build().unwrap());
    assert!(matches!(rpf.entry(1).kind, EntryKind::Resource { size: 0x0100_0010, .. }));
    assert_eq!(rpf.read(1).unwrap().len(), 0x0100_0010);
}

#[test]
fn entries_can_be_copied_from_another_archive_unchanged() {
    let s = Scratch::new();
    let source = Arc::new(
        s.open("src.rpf", &flat(vec![file("a.bin", b"payload"), Item::Dir { name: "d", first: 3, count: 0 }])).unwrap(),
    );
    let mut w = ArchiveWriter::new();
    w.add_copy("copied/a.bin", Arc::clone(&source), 1);
    let rpf = reopen(&s, &w.build().unwrap());
    let dir = rpf.find_child(Rpf7::ROOT, "copied").unwrap();
    assert_eq!(rpf.read(rpf.find_child(dir, "a.bin").unwrap()).unwrap(), b"payload");

    let mut w = ArchiveWriter::new();
    w.add_copy("copied/dir", Arc::clone(&source), Rpf7::ROOT);
    assert!(error_text(w.build()).contains("copied/dir: is a directory"));
}

#[test]
fn aes_encrypted_entries_cannot_be_copied() {
    let s = Scratch::new();
    let key = [5u8; 32];
    let mut bytes = flat(vec![Item::File { name: "e.bin", data: vec![1; 16], compress: false, flag: 1 }]);
    encrypt_toc_aes(&mut bytes, &key);
    let source = Arc::new(Rpf7::open(&s.write("aes.rpf", &bytes), Some(fake_keys(key, [0; 4]))).unwrap());
    let mut w = ArchiveWriter::new();
    w.add_copy("e.bin", source, 1);
    assert!(error_text(w.build()).contains("e.bin: AES-encrypted entries cannot be copied"));
}

#[test]
fn resources_added_from_files_keep_their_version() {
    let s = Scratch::new();
    let mut w = ArchiveWriter::new();
    w.add_resource_file("r.ydr", rsc7(0x2C)).unwrap();
    let rpf = reopen(&s, &w.build().unwrap());
    assert_eq!(rpf.entry(1).resource_version(), Some(0x2C));
    assert!(w.add_resource_file("r.ysc", rsc7(1)).is_err());
}

fn base(s: &Scratch) -> std::path::PathBuf {
    let mut w = ArchiveWriter::new();
    w.add_file("data/a.txt", b"a".repeat(300)).unwrap();
    w.add_file("top.txt", b"top".to_vec()).unwrap();
    s.write("edit.rpf", &w.build().unwrap())
}

fn reload(path: &std::path::Path) -> Rpf7 {
    Rpf7::open(path, None).unwrap()
}

#[test]
fn an_editor_reports_what_exists() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    assert_eq!(ed.path(), path);
    assert_eq!(ed.archive().entries().len(), 4);
    assert_eq!(ed.exists("TOP.txt"), Some(false));
    assert_eq!(ed.exists("data"), Some(true));
    assert_eq!(ed.exists("\\data\\"), Some(true));
    assert_eq!(ed.exists("data/a.txt"), Some(false));
    assert_eq!(ed.exists("missing"), None);
    ed.create_dir("empty").unwrap();
    assert_eq!(ed.exists("empty"), Some(true));
}

#[test]
fn an_unchanged_editor_commits_nothing() {
    let s = Scratch::new();
    let path = base(&s);
    let before = std::fs::read(&path).unwrap();
    let ed = ArchiveEditor::open(&path, None).unwrap();
    let stats = ed.commit(&mut |_| panic!("no backup is needed")).unwrap();
    assert!(!stats.changed);
    assert_eq!((stats.appended, stats.relocated, stats.new_len), (0, 0, 0));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn removing_nothing_is_not_a_change() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    assert_eq!(ed.remove("nothing/here"), 0);
    assert!(!ed.commit(&mut |_| Ok(())).unwrap().changed);
}

#[test]
fn files_and_folders_cannot_swap_places() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    let entry = || file_entry("x", b"x".to_vec()).unwrap();
    assert!(error_text(ed.set("data", entry())).contains("data is a directory"));
    assert!(error_text(ed.set("", entry())).contains("empty path"));
    assert!(error_text(ed.set("//", entry())).contains("empty path"));
    assert!(error_text(ed.create_dir("top.txt")).contains("top.txt is a file"));
}

#[test]
fn removing_a_folder_takes_everything_below_it() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    ed.create_dir("data/extra").unwrap();
    assert_eq!(ed.remove("DATA"), 3);
    assert_eq!(ed.exists("data/a.txt"), None);
    ed.commit(&mut |_| Ok(())).unwrap();
    let rpf = reload(&path);
    assert!(rpf.find_child(Rpf7::ROOT, "data").is_none());
    assert!(rpf.find_child(Rpf7::ROOT, "top.txt").is_some());
}

#[test]
fn renaming_moves_files_and_folders_with_their_content() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    ed.rename("top.txt", "moved/deeper/top.txt").unwrap();
    ed.rename("Data", "Renamed").unwrap();
    ed.commit(&mut |_| Ok(())).unwrap();
    let rpf = reload(&path);
    let renamed = rpf.find_child(Rpf7::ROOT, "renamed").unwrap();
    assert_eq!(rpf.entry(renamed).name, "Renamed");
    assert_eq!(rpf.read(rpf.find_child(renamed, "a.txt").unwrap()).unwrap(), b"a".repeat(300));
    let moved = rpf.find_child(Rpf7::ROOT, "moved").unwrap();
    let deeper = rpf.find_child(moved, "deeper").unwrap();
    assert_eq!(rpf.read(rpf.find_child(deeper, "top.txt").unwrap()).unwrap(), b"top");
}

#[test]
fn rename_refuses_a_missing_source_or_an_existing_target() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    assert!(matches!(ed.rename("nothing", "x"), Err(RpfError::NotFound(p)) if p == "nothing"));
    assert!(error_text(ed.rename("top.txt", "DATA")).contains("DATA already exists"));
    ed.rename("top.txt", "TOP.TXT").unwrap();
    assert_eq!(ed.exists("top.txt"), Some(false));
}

#[test]
fn a_failing_backup_stops_the_commit_before_anything_is_written() {
    let s = Scratch::new();
    let path = base(&s);
    let before = std::fs::read(&path).unwrap();
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    ed.set("new.bin", file_entry("new.bin", vec![9; 2000]).unwrap()).unwrap();
    let err = ed.commit(&mut |_| Err(RpfError::Edit("no journal".into()))).err().unwrap();
    assert_eq!(err.to_string(), "no journal");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn the_backup_describes_the_overwritten_start_and_the_lengths() {
    let s = Scratch::new();
    let path = base(&s);
    let before = std::fs::read(&path).unwrap();
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    let raw = RawEntry::Binary { data: vec![9; 2000], compressed: false, size: 2000, encrypted: false };
    ed.set("new.bin", raw).unwrap();
    let mut backup = None;
    let stats = ed
        .commit(&mut |b| {
            backup = Some(b.clone());
            Ok(())
        })
        .unwrap();
    let backup = backup.unwrap();
    assert_eq!(backup.old_len, before.len() as u64);
    assert_eq!(backup.new_len, stats.new_len);
    assert_eq!(backup.region, before[..backup.region.len()]);
    assert_eq!(backup.region.len() % 512, 0);
    assert_eq!(stats.new_len, std::fs::metadata(&path).unwrap().len());
    assert!(stats.changed && stats.appended >= 2000);
}

#[test]
fn restoring_a_backup_needs_the_length_it_was_taken_for() {
    let s = Scratch::new();
    let path = base(&s);
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    ed.set("new.bin", file_entry("new.bin", vec![9; 2000]).unwrap()).unwrap();
    let mut backup = None;
    ed.commit(&mut |b| {
        backup = Some(b.clone());
        Ok(())
    })
    .unwrap();
    let backup = backup.unwrap();
    let mut longer = std::fs::read(&path).unwrap();
    longer.push(0);
    std::fs::write(&path, &longer).unwrap();
    let err = backup.restore(&path).err().unwrap();
    assert!(err.to_string().contains("archive changed since"), "{err}");
    assert!(backup.restore(&s.path().join("gone.rpf")).is_err());
}

#[test]
fn aes_archives_cannot_be_edited_and_damaged_ones_do_not_open() {
    let s = Scratch::new();
    let key = [5u8; 32];
    let mut bytes = flat(vec![file("a.bin", b"x")]);
    encrypt_toc_aes(&mut bytes, &key);
    let path = s.write("aes.rpf", &bytes);
    let err = ArchiveEditor::open(&path, Some(fake_keys(key, [0; 4]))).err().unwrap();
    assert!(err.to_string().contains("AES-encrypted archives cannot be edited"), "{err}");
    let junk = s.write("junk.rpf", b"not an archive at all, but long enough");
    assert!(matches!(ArchiveEditor::open(&junk, None), Err(RpfError::BadMagic(..))));
}

#[test]
fn a_large_resource_added_by_the_editor_keeps_its_size() {
    let s = Scratch::new();
    let path = base(&s);
    let mut data = vec![0u8; 0x0100_0010];
    data[..4].copy_from_slice(b"RSC7");
    let mut ed = ArchiveEditor::open(&path, None).unwrap();
    ed.set("big.ydr", RawEntry::Resource { data, system_flags: 0x2000_0001, graphics_flags: 0x3000_0001 }).unwrap();
    ed.commit(&mut |_| Ok(())).unwrap();
    let rpf = reload(&path);
    let id = rpf.find_child(Rpf7::ROOT, "big.ydr").unwrap();
    assert_eq!(rpf.entry(id).size(), 0x0100_0010);
}

#[test]
fn empty_directories_are_kept_and_removed_with_their_parent() {
    let s = Scratch::new();
    let mut w = ArchiveWriter::new();
    w.add_dir("stream\\empty/");
    w.add_dir("other");
    w.add_file("stream/a.txt", b"a".to_vec()).unwrap();
    assert_eq!(w.remove("other"), 0, "only files are counted");
    let rpf = reopen(&s, &w.build().unwrap());
    let stream = rpf.find_child(0, "stream").expect("stream");
    let empty = rpf.find_child(stream, "empty").expect("the empty folder is stored");
    assert!(matches!(rpf.entry(empty).kind, EntryKind::Directory { .. }));
    assert!(rpf.find_child(0, "other").is_none());
}
