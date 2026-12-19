//! Editing GTA IV image archives and packages in place, with undo.

mod common;

use std::path::PathBuf;

use common::Scratch;
use common::gta4::{Item, img_file, img3, package, package_flat};
use rage_resource::{rsc5_flags_for, write_rsc5};
use rage_rpf::gta4_editor::{ImgEdit, check_table, commit_img, commit_img_with};
use rage_rpf::gta4_rpf_editor::{RpfEdit, commit_rpf, commit_rpf_with};
use rage_rpf::{Gta4Archive, RpfError};

fn img_path(s: &Scratch) -> PathBuf {
    s.write("a.img", &img3(&[img_file("one.txt", b"first"), img_file("Two.dat", &vec![7u8; 3000])]))
}

fn read_all(path: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let a = Gta4Archive::open(path, None).unwrap();
    let mut out = Vec::new();
    rage_rpf::vfs::walk_gta4(&a, Gta4Archive::ROOT, "", &mut |id, p| {
        if !a.entry(id).is_dir() {
            out.push((p.to_owned(), a.read(id).unwrap()));
        }
    });
    out
}

fn set(name: &str, data: &[u8]) -> ImgEdit {
    ImgEdit::Set { name: name.into(), data: data.to_vec() }
}

fn err_text<T>(r: Result<T, RpfError>) -> String {
    r.err().expect("an error").to_string()
}

#[test]
fn an_image_is_edited_and_the_edit_is_undone_exactly() {
    let s = Scratch::new();
    let path = img_path(&s);
    let original = std::fs::read(&path).unwrap();
    let (backup, stats) = commit_img(
        &path,
        None,
        &[set("ONE.TXT", b"replaced"), set("new.bin", &vec![9u8; 5000]), ImgEdit::Remove { name: "two.dat".into() }],
    )
    .unwrap();
    assert!(stats.changed && stats.appended >= 2048 + 6144);
    assert_eq!(stats.new_len, std::fs::metadata(&path).unwrap().len());
    let files = read_all(&path);
    assert_eq!(
        files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        ["one.txt", "new.bin"],
        "a replaced entry keeps its name"
    );
    assert_eq!(files[0].1, b"replaced");
    assert_eq!(files[1].1, vec![9u8; 5000]);
    backup.restore(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn an_image_without_edits_changes_nothing() {
    let s = Scratch::new();
    let path = img_path(&s);
    let (backup, stats) = commit_img(&path, None, &[]).unwrap();
    assert!(!stats.changed);
    assert_eq!(stats.appended, 0);
    assert_eq!(backup.old_len, stats.new_len);
    assert_eq!(read_all(&path).len(), 2);
}

#[test]
fn renaming_an_image_entry_keeps_its_data() {
    let s = Scratch::new();
    let path = img_path(&s);
    commit_img(&path, None, &[ImgEdit::Rename { from: "ONE.txt".into(), to: "uno.txt".into() }]).unwrap();
    let files = read_all(&path);
    assert_eq!(files[0], ("uno.txt".to_owned(), b"first".to_vec()));
}

#[test]
fn image_edits_with_a_missing_or_taken_name_are_refused() {
    let s = Scratch::new();
    let path = img_path(&s);
    let before = std::fs::read(&path).unwrap();
    assert!(
        matches!(commit_img(&path, None, &[ImgEdit::Remove { name: "nope".into() }]), Err(RpfError::NotFound(n)) if n == "nope")
    );
    assert!(matches!(
        commit_img(&path, None, &[ImgEdit::Rename { from: "nope".into(), to: "x".into() }]),
        Err(RpfError::NotFound(_))
    ));
    let taken = ImgEdit::Rename { from: "one.txt".into(), to: "TWO.DAT".into() };
    assert!(err_text(commit_img(&path, None, &[taken])).contains("TWO.DAT already exists"));
    assert_eq!(std::fs::read(&path).unwrap(), before, "a refused edit leaves the file alone");
}

#[test]
fn resources_are_stored_with_the_type_and_flags_of_their_header() {
    let s = Scratch::new();
    let path = img_path(&s);
    let (flags, sys, gfx) = rsc5_flags_for(300, 700, 0);
    let rsc = write_rsc5(110, flags, &vec![1; sys], &vec![2; gfx]).unwrap();
    commit_img(&path, None, &[set("car.wdr", &rsc)]).unwrap();
    let a = Gta4Archive::open(&path, None).unwrap();
    let id = a.find_child(Gta4Archive::ROOT, "car.wdr").unwrap();
    assert_eq!(a.entry(id).resource_type(), Some(110));
    assert_eq!(a.entry(id).resource_sizes(), Some((sys, gfx)));
    assert_eq!(a.read_resource(id).unwrap().system, vec![1; sys]);
}

/// The padding field of entry `i` in a plain image, and where its high byte lies.
fn pad_field(bytes: &[u8], i: usize) -> (u16, usize) {
    let at = 20 + i * 16 + 14;
    (u16::from_le_bytes([bytes[at], bytes[at + 1]]), at + 1)
}

#[test]
fn resources_carry_the_resource_bit_and_images_without_it_are_repaired() {
    let s = Scratch::new();
    let path = img_path(&s);
    let (flags, sys, gfx) = rsc5_flags_for(300, 700, 0);
    let rsc = write_rsc5(110, flags, &vec![1; sys], &vec![2; gfx]).unwrap();
    commit_img(&path, None, &[set("car.wft", &rsc), set("one.txt", b"abc")]).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let padding = (rsc.len().next_multiple_of(2048) - rsc.len()) as u16;
    assert_eq!(pad_field(&bytes, 0).0, 2045, "a plain file has only its padding");
    let (pad, high_byte) = pad_field(&bytes, 2);
    assert_eq!(pad, 0x2000 | padding);

    // As OpenRAGE 0.8 wrote it: the bit is missing. Changing another entry sets it.
    bytes[high_byte] &= !0x20;
    std::fs::write(&path, &bytes).unwrap();
    commit_img(&path, None, &[ImgEdit::Rename { from: "one.txt".into(), to: "uno.txt".into() }]).unwrap();
    let repaired = std::fs::read(&path).unwrap();
    assert_eq!(pad_field(&repaired, 0).0, 2045);
    assert_eq!(pad_field(&repaired, 2).0, 0x2000 | padding);
}

/// The reported case (#290): a vehicle's `.wtd` and `.wft` replaced in a plain image.
#[test]
fn replaced_vehicle_files_get_the_entries_the_game_expects() {
    let s = Scratch::new();
    let path = img_path(&s);
    let file = |kind: u32, fill: u8, len: usize| {
        let (flags, sys, gfx) = rsc5_flags_for(len, len * 3, 0xC000_0000);
        write_rsc5(kind, flags, &vec![fill; sys], &(0..gfx).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>()).unwrap()
    };
    commit_img(&path, None, &[set("turismo.wtd", &file(8, 1, 500)), set("turismo.wft", &file(112, 2, 900))]).unwrap();
    let (wtd, wft) = (file(8, 3, 9000), file(112, 4, 20_000));
    // The second as OpenRAGE extracts it: whole blocks, with the padding behind it.
    let mut extracted = wft.clone();
    extracted.resize(wft.len().next_multiple_of(2048), 0);
    commit_img(&path, None, &[set("Turismo.wtd", &wtd), set("Turismo.wft", &extracted)]).unwrap();

    // The hand-made image has no padding for its plain files.
    let (entries, differ) = check_table(&path, None).unwrap();
    assert_eq!((entries, differ), (4, vec!["one.txt".to_owned(), "Two.dat".to_owned()]));
    let bytes = std::fs::read(&path).unwrap();
    for (i, (kind, data)) in [(8, &wtd), (112, &wft)].into_iter().enumerate() {
        let e = &bytes[20 + (i + 2) * 16..][..16];
        let word = |at: usize| u32::from_le_bytes(e[at..at + 4].try_into().unwrap());
        let (_, flags) = rage_resource::rsc5_header(data).unwrap();
        assert_eq!((word(0), word(4)), (flags | 0xC000_0000, kind));
        let start = word(8) as usize * 2048;
        assert_eq!(&bytes[start..start + data.len()], &data[..]);
        assert_eq!(pad_field(&bytes, i + 2).0 & !0x7FF, 0x2000);
    }

    // An entry without the bit is what the game refused.
    let mut broken = bytes;
    let (_, high_byte) = pad_field(&broken, 3);
    broken[high_byte] &= !0x20;
    let damaged = s.write("broken.img", &broken);
    assert_eq!(check_table(&damaged, None).unwrap().1.last().unwrap(), "turismo.wft");
}

#[test]
fn an_entry_of_65536_blocks_is_too_large() {
    let s = Scratch::new();
    let path = img_path(&s);
    let huge = vec![0u8; 65_536 * 2048];
    assert!(err_text(commit_img(&path, None, &[set("huge.bin", &huge)])).contains("is too large for an image archive"));
}

#[test]
fn a_table_that_outgrows_its_room_moves_the_first_entries() {
    let s = Scratch::new();
    let path = img_path(&s);
    let original = std::fs::read(&path).unwrap();
    let edits: Vec<ImgEdit> = (0..200).map(|i| set(&format!("file_with_a_long_name_{i:04}.txt"), b"x")).collect();
    let (backup, stats) = commit_img(&path, None, &edits).unwrap();
    assert!(stats.relocated >= 1);
    let files = read_all(&path);
    assert_eq!(files.len(), 202);
    assert_eq!(files[0], ("one.txt".to_owned(), b"first".to_vec()));
    backup.restore(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn a_failing_backup_callback_stops_an_image_edit_before_any_write() {
    let s = Scratch::new();
    let path = img_path(&s);
    let before = std::fs::read(&path).unwrap();
    let err = commit_img_with(&path, None, &[set("n.bin", b"x")], &mut |_| Err(RpfError::Edit("no journal".into())))
        .err()
        .unwrap();
    assert_eq!(err.to_string(), "no journal");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn files_that_are_no_images_cannot_be_edited_as_images() {
    let s = Scratch::new();
    let junk = s.write("junk.img", &[0x42; 64]);
    assert!(matches!(commit_img(&junk, None, &[]), Err(RpfError::KeysRequired(_))));
    let missing = s.path().join("missing.img");
    assert!(matches!(commit_img(&missing, None, &[]), Err(RpfError::Io(_))));
    let mut bad_count = img3(&[img_file("a", b"x")]);
    bad_count[12..16].copy_from_slice(&1u32.to_le_bytes());
    let bad = s.write("bad.img", &bad_count);
    assert!(err_text(commit_img(&bad, None, &[])).contains("entries in a 1-byte table"));
    let mut no_names = img3(&[img_file("a", b"x"), img_file("b", b"y")]);
    no_names[12..16].copy_from_slice(&32u32.to_le_bytes());
    let none = s.write("none.img", &no_names);
    assert!(err_text(commit_img(&none, None, &[])).contains("names are missing"));
}

fn package_path(s: &Scratch) -> PathBuf {
    s.write(
        "p.rpf",
        &package(
            false,
            &[
                Item::Dir { name: "", first: 1, count: 2 },
                Item::Dir { name: "data", first: 3, count: 1 },
                Item::File { name: "top.txt", data: b"top".to_vec() },
                Item::File { name: "a.txt", data: b"alpha".to_vec() },
            ],
        ),
    )
}

fn rset(path: &str, data: &[u8]) -> RpfEdit {
    RpfEdit::Set { path: path.into(), data: data.to_vec() }
}

#[test]
fn a_package_is_edited_and_the_edit_is_undone_exactly() {
    let s = Scratch::new();
    let path = package_path(&s);
    let original = std::fs::read(&path).unwrap();
    let (backup, stats) = commit_rpf(
        &path,
        None,
        &[
            rset("data/a.txt", b"changed"),
            rset("new/deep/file.bin", &vec![3u8; 4000]),
            RpfEdit::Rename { from: "TOP.txt".into(), to: "data/moved.txt".into() },
            RpfEdit::CreateDir { path: "empty".into() },
        ],
    )
    .unwrap();
    assert!(stats.changed);
    let files = read_all(&path);
    let find = |p: &str| files.iter().find(|f| f.0 == p).map(|f| f.1.clone());
    assert_eq!(find("data/a.txt").unwrap(), b"changed");
    assert_eq!(find("data/moved.txt").unwrap(), b"top");
    assert_eq!(find("new/deep/file.bin").unwrap(), vec![3u8; 4000]);
    assert!(find("top.txt").is_none());
    let a = Gta4Archive::open(&path, None).unwrap();
    assert!(a.entry(a.find_child(Gta4Archive::ROOT, "empty").unwrap()).is_dir());
    backup.restore(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn removing_a_folder_removes_what_is_in_it() {
    let s = Scratch::new();
    let path = package_path(&s);
    commit_rpf(&path, None, &[RpfEdit::Remove { path: "DATA".into() }]).unwrap();
    let files = read_all(&path);
    assert_eq!(files, [("top.txt".to_owned(), b"top".to_vec())]);
}

#[test]
fn package_edits_with_bad_paths_are_refused_and_nothing_is_written() {
    let s = Scratch::new();
    let path = package_path(&s);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(commit_rpf(&path, None, &[RpfEdit::Remove { path: "nope".into() }]), Err(RpfError::NotFound(_))));
    assert!(matches!(
        commit_rpf(&path, None, &[RpfEdit::Remove { path: "nope/deeper".into() }]),
        Err(RpfError::NotFound(_))
    ));
    assert!(
        err_text(commit_rpf(&path, None, &[RpfEdit::Remove { path: "/".into() }])).contains("cannot change the root")
    );
    assert!(
        err_text(commit_rpf(&path, None, &[rset("top.txt/inner.txt", b"x")]))
            .contains("top.txt is a file, not a folder")
    );
    assert!(err_text(commit_rpf(&path, None, &[rset("data", b"x")])).contains("data already exists"));
    let to_existing = RpfEdit::Rename { from: "top.txt".into(), to: "data/a.txt".into() };
    assert!(err_text(commit_rpf(&path, None, &[to_existing])).contains("data/a.txt already exists"));
    assert!(err_text(commit_rpf(&path, None, &[rset("bad\0name", b"x")])).contains("is not a valid name"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_package_without_edits_is_not_changed() {
    let s = Scratch::new();
    let path = package_path(&s);
    let (_, stats) = commit_rpf(&path, None, &[]).unwrap();
    assert!(!stats.changed);
    assert_eq!(read_all(&path).len(), 2);
}

#[test]
fn a_package_rewrites_resources_with_their_type() {
    let s = Scratch::new();
    let path = package_path(&s);
    commit_rpf(&path, None, &[rset("t.wtd", b"RSC\x05\x08\0\0\0\x10\0\0\0zz")]).unwrap();
    let a = Gta4Archive::open(&path, None).unwrap();
    let id = a.find_child(Gta4Archive::ROOT, "t.wtd").unwrap();
    assert_eq!(a.entry(id).resource_type(), Some(8));
}

#[test]
fn a_failing_backup_callback_stops_a_package_edit() {
    let s = Scratch::new();
    let path = package_path(&s);
    let before = std::fs::read(&path).unwrap();
    let err = commit_rpf_with(&path, None, &[rset("n.bin", b"x")], &mut |_| Err(RpfError::Edit("stop".into())))
        .err()
        .unwrap();
    assert_eq!(err.to_string(), "stop");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn audio_packages_are_edited_by_name_or_hash() {
    let s = Scratch::new();
    let path = s.write("a.rpf", &package_flat(true, vec![Item::File { name: "general", data: b"snd".to_vec() }]));
    commit_rpf(&path, None, &[rset("061b65da", b"new sound"), RpfEdit::Remove { path: "6b34fe60".into() }]).unwrap();
    let a = Gta4Archive::open(&path, None).unwrap();
    assert!(a.find_child(Gta4Archive::ROOT, "general").is_none());
    let id = a.find_child(Gta4Archive::ROOT, "061b65da").unwrap();
    assert_eq!(a.read(id).unwrap(), b"new sound");
}

#[test]
fn files_that_are_no_packages_cannot_be_edited_as_packages() {
    let s = Scratch::new();
    let junk = s.write("junk.rpf", &[0x42; 4096]);
    assert!(err_text(commit_rpf(&junk, None, &[])).contains("not an RPF2 or RPF3 package"));
    let mut empty = package_flat(false, vec![]);
    empty[8..12].copy_from_slice(&0u32.to_le_bytes());
    let none = s.write("none.rpf", &empty);
    assert!(err_text(commit_rpf(&none, None, &[])).contains("0 entries in a"));
    let mut odd = package_flat(false, vec![]);
    odd[4..8].copy_from_slice(&17u32.to_le_bytes());
    let odd = s.write("odd.rpf", &odd);
    assert!(err_text(commit_rpf(&odd, None, &[])).contains("entries in a 17-byte table"));
    let mut locked = package_flat(false, vec![]);
    locked[16..20].copy_from_slice(&1u32.to_le_bytes());
    let locked = s.write("locked.rpf", &locked);
    assert!(matches!(commit_rpf(&locked, None, &[]), Err(RpfError::KeysRequired(_))));
}

#[test]
fn a_package_that_nests_folders_too_deeply_is_refused() {
    let s = Scratch::new();
    let mut items = Vec::new();
    for i in 0..70u32 {
        items.push(Item::Dir { name: "d", first: i + 1, count: 1 });
    }
    items.push(Item::File { name: "f", data: b"x".to_vec() });
    let path = s.write("deep.rpf", &package(false, &items));
    assert!(err_text(commit_rpf(&path, None, &[])).contains("folders nested too deeply"));
}
