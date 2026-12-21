use std::fs;

use super::*;
use crate::util::test_support::*;

fn ok(result: Result<(Listing, Option<String>), RpfError>) -> (Listing, Option<String>) {
    match result {
        Ok(v) => v,
        Err(e) => panic!("listing failed: {e}"),
    }
}

fn error(result: Result<(Listing, Option<String>), RpfError>) -> RpfError {
    match result {
        Ok((l, _)) => panic!("listed {:?}", l.vpath),
        Err(e) => e,
    }
}

fn names(l: &Listing) -> Vec<String> {
    let mut names: Vec<String> = l.items.iter().map(|i| i.name.clone()).collect();
    names.sort();
    names
}

fn find<'a>(l: &'a Listing, name: &str) -> &'a Item {
    l.items.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("{name} in {:?}", names(l)))
}

fn list_in(dir: &Path, vpath: &str) -> (Listing, Option<String>) {
    ok(list(dir, vpath, None, false))
}

#[test]
fn the_game_folder_lists_files_folders_and_archives() {
    let s = game_folder();
    let (l, select) = list_in(&game_path(&s), "");
    assert_eq!(select, None);
    assert_eq!(l.vpath, "");
    assert!(matches!(&l.location, Location::Disk(p) if *p == game_path(&s)));
    assert_eq!(names(&l), ["GTA5.exe", "common.rpf", "mods", "readme.txt"]);
    assert_eq!(find(&l, "common.rpf").kind, ItemKind::Archive);
    assert_eq!(find(&l, "mods").kind, ItemKind::Dir);
    assert_eq!(find(&l, "readme.txt").kind, ItemKind::File);
    assert_eq!(find(&l, "readme.txt").size, 5);
    assert_eq!(find(&l, "mods").size, 0);
}

#[test]
fn an_image_that_is_not_a_gta_four_image_is_a_plain_file() {
    let s = Scratch::new("img");
    s.write("fake.img", b"not an image");
    s.write("pool.ttpf", b"x");
    let (l, _) = list_in(s.path(), "");
    assert_eq!(find(&l, "fake.img").kind, ItemKind::File);
    assert_eq!(find(&l, "pool.ttpf").kind, ItemKind::Archive);
}

#[test]
fn a_file_lists_its_folder_with_the_file_selected() {
    let s = game_folder();
    let (l, select) = list_in(&game_path(&s), "readme.txt");
    assert_eq!(select.as_deref(), Some("readme.txt"));
    assert_eq!(l.vpath, "");
    assert!(names(&l).contains(&"readme.txt".to_owned()));
}

#[test]
fn paths_are_matched_ignoring_case_and_separator_style() {
    let s = game_folder();
    let (l, _) = list_in(&game_path(&s), "COMMON.RPF\\Data");
    assert_eq!(l.vpath, "COMMON.RPF/Data");
    assert_eq!(names(&l), ["config.xml", "hello.txt"]);
}

#[test]
fn a_missing_path_is_not_found() {
    let s = game_folder();
    assert!(
        matches!(error(list(&game_path(&s), "nothing/here", None, false)), RpfError::NotFound(p) if p == "nothing/here")
    );
    assert!(matches!(error(list(&game_path(&s), "common.rpf/nope", None, false)), RpfError::NotFound(_)));
}

#[test]
fn an_archive_lists_its_entries_with_their_kinds() {
    let s = game_folder();
    let (l, _) = list_in(&game_path(&s), "common.rpf");
    assert!(matches!(l.location, Location::Archive(..)));
    assert_eq!(names(&l), ["data", "inner.rpf", "sounds.awc", "textures"]);
    assert_eq!(find(&l, "data").kind, ItemKind::Dir);
    assert_eq!(find(&l, "inner.rpf").kind, ItemKind::Archive);
    assert_eq!(find(&l, "sounds.awc").kind, ItemKind::File);
    assert!(l.items.iter().all(|i| i.entry.is_some()));
    let (l, _) = list_in(&game_path(&s), "common.rpf/textures");
    let ytd = find(&l, "test.ytd");
    assert_eq!(ytd.kind, ItemKind::Resource);
    assert!(ytd.info.starts_with('v'), "{}", ytd.info);
}

#[test]
fn a_nested_archive_lists_like_a_folder_and_selects_a_file_in_it() {
    let s = game_folder();
    let (l, select) = list_in(&game_path(&s), "common.rpf/inner.rpf");
    assert_eq!((names(&l), select), (vec!["deep".to_owned()], None));
    let (l, select) = list_in(&game_path(&s), "common.rpf/inner.rpf/deep/note.txt");
    assert_eq!(l.vpath, "common.rpf/inner.rpf/deep");
    assert_eq!(select.as_deref(), Some("note.txt"));
    assert_eq!(find(&l, "note.txt").size, 12);
}

#[test]
fn a_texture_dictionary_opens_as_a_folder_of_textures() {
    let s = game_folder();
    let (l, select) = list_in(&game_path(&s), "common.rpf/textures/test.ytd");
    assert_eq!(select, None);
    assert!(matches!(&l.location, Location::Textures { dict, read_only: false } if dict.textures.len() == 2));
    let alpha = &l.items[0];
    assert_eq!((alpha.name.as_str(), alpha.kind, alpha.size), ("alpha", ItemKind::Texture, 32));
    assert_eq!(alpha.info, format!("8×8 {}", rage_formats::texture::Format::BC1_UNORM.name()));
    let beta = &l.items[1];
    assert_eq!((beta.name.as_str(), beta.size), ("beta", 64));
    assert_eq!(beta.info, format!("4×4 {}", rage_formats::texture::Format::B8G8R8A8_UNORM.name()));
}

#[test]
fn a_texture_name_inside_a_dictionary_opens_the_dictionary_with_it_selected() {
    let s = game_folder();
    let (l, select) = list_in(&game_path(&s), "common.rpf/textures/test.ytd/beta");
    assert_eq!(l.vpath, "common.rpf/textures/test.ytd");
    assert_eq!(select.as_deref(), Some("beta"));
    assert_eq!(names(&l), ["alpha", "beta"]);
}

#[test]
fn an_audio_container_opens_as_a_folder_of_sounds() {
    let s = game_folder();
    let (l, _) = list_in(&game_path(&s), "common.rpf/sounds.awc");
    assert!(matches!(l.location, Location::Audio { .. }));
    assert_eq!(l.items.len(), 1);
    let sound = &l.items[0];
    assert_eq!((sound.name.as_str(), sound.kind, sound.size), ("00000007", ItemKind::Sound, 8));
    assert_eq!(sound.info, "0:02.0");
}

#[test]
fn a_damaged_audio_container_is_a_bad_resource() {
    let s = Scratch::new("badawc");
    let mut w = rage_rpf::ArchiveWriter::new();
    w.add_file("broken.awc", b"not audio at all".to_vec()).unwrap();
    s.write("common.rpf", &w.build().unwrap());
    match error(list(s.path(), "common.rpf/broken.awc", None, false)) {
        RpfError::BadResource { path, .. } => assert_eq!(path, "common.rpf/broken.awc"),
        other => panic!("{other}"),
    }
}

#[test]
fn a_truncated_texture_dictionary_fails_to_inflate() {
    let s = Scratch::new("badytd");
    let mut dict = ytd_bytes();
    dict.truncate(20);
    let mut w = rage_rpf::ArchiveWriter::new();
    w.add_resource_file("bad.ytd", dict).unwrap();
    s.write("common.rpf", &w.build().unwrap());
    assert!(matches!(
        error(list(s.path(), "common.rpf/bad.ytd", None, false)),
        RpfError::Inflate { entry, .. } if entry == "bad.ytd"
    ));
}

#[test]
fn a_model_without_textures_inside_a_loose_file_is_not_found() {
    let s = game_folder();
    assert!(matches!(error(list(&game_path(&s), "common.rpf/car.ydr/textures", None, false)), RpfError::NotFound(_)));
}

#[test]
fn a_gta_four_image_lists_its_entries() {
    let s = Scratch::new("gta4");
    img_bytes(&s, &[("b.txt", b"xyz"), ("c.bin", b"0123456789")]);
    let (l, _) = list_in(&s.path().join("game"), "pc/models.img");
    assert!(matches!(l.location, Location::Gta4(..)));
    assert_eq!(names(&l), ["b.txt", "c.bin"]);
    assert_eq!(find(&l, "c.bin").size, 10);
    assert_eq!(find(&l, "c.bin").kind, ItemKind::File);
    let (l, select) = list_in(&s.path().join("game"), "pc/models.img/b.txt");
    assert_eq!((l.vpath.as_str(), select.as_deref()), ("pc/models.img", Some("b.txt")));
}

#[test]
fn the_mods_view_hides_the_mods_folder_and_marks_what_it_changes() {
    let s = game_folder();
    let game = game_path(&s);
    s.write("game/x64/a.bin", b"a");
    s.write("game/mods/x64/b.bin", b"bb");
    s.write("game/mods/readme.txt", b"replaced!");
    s.write("game/mods/new.bin", b"nn");
    s.write("game/mods/.openrage/journal.txt", b"j");
    let (l, _) = ok(list(&game, "", None, true));
    let marks: Vec<_> = {
        let mut v: Vec<_> = l.items.iter().map(|i| (i.name.as_str(), i.size, i.mark)).collect();
        v.sort_by_key(|t| t.0);
        v
    };
    assert_eq!(
        marks,
        [
            ("GTA5.exe", 0, None),
            ("common.rpf", l.items.iter().find(|i| i.name == "common.rpf").unwrap().size, None),
            ("new.bin", 2, Some(Mark::New)),
            ("readme.txt", 9, Some(Mark::Replaced)),
            ("x64", 0, Some(Mark::ContainsMods)),
        ]
    );
}

#[test]
fn a_folder_in_the_mods_view_shows_its_mods_counterpart() {
    let s = game_folder();
    let game = game_path(&s);
    s.write("game/x64/a.bin", b"a");
    s.write("game/mods/x64/b.bin", b"bb");
    s.write("game/mods/x64/a.bin", b"aaaa");
    let (l, _) = ok(list(&game, "x64", None, true));
    let view: Vec<_> = {
        let mut v: Vec<_> = l.items.iter().map(|i| (i.name.as_str(), i.size, i.mark)).collect();
        v.sort_by_key(|t| t.0);
        v
    };
    assert_eq!(view, [("a.bin", 4, Some(Mark::Replaced)), ("b.bin", 2, Some(Mark::New))]);
    let (plain, _) = list_in(&game, "x64");
    assert_eq!(plain.items.len(), 1);
    assert_eq!(plain.items[0].mark, None);
}

#[test]
fn a_folder_only_in_mods_is_all_new() {
    let s = game_folder();
    s.write("game/mods/only/c.bin", b"c");
    let (l, _) = ok(list(&game_path(&s), "only", None, true));
    assert_eq!(l.origin, Origin::Mods);
    assert_eq!(l.items.len(), 1);
    assert_eq!(l.items[0].mark, Some(Mark::New));
}

#[test]
fn a_replaced_archive_lists_the_copy_in_mods() {
    let s = game_folder();
    let mut w = rage_rpf::ArchiveWriter::new();
    w.add_file("changed/file.bin", b"x".to_vec()).unwrap();
    s.write("game/mods/common.rpf", &w.build().unwrap());
    let (l, _) = ok(list(&game_path(&s), "common.rpf", None, true));
    assert_eq!(l.origin, Origin::Mods);
    assert_eq!(names(&l), ["changed"]);
    let (base, _) = list_in(&game_path(&s), "common.rpf");
    assert_eq!(names(&base).len(), 4);
}

#[test]
fn only_the_listing_of_the_game_root_loses_the_overlay_folder() {
    let s = game_folder();
    s.write("game/sub/mods/x.bin", b"x");
    let mut l = listing("sub", Location::History, vec![item("mods", ItemKind::Dir), item(".openrage", ItemKind::Dir)]);
    merge_mods(&game_path(&s), &mut l);
    assert_eq!(l.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["mods"]);
    let mut root = listing("", Location::History, vec![item("mods", ItemKind::Dir), item("MODS", ItemKind::Dir)]);
    merge_mods(&game_path(&s), &mut root);
    let left: Vec<_> = root.items.iter().map(|i| (i.name.as_str(), i.mark)).collect();
    assert_eq!(left, [("x64", Some(Mark::New))]);
}

#[test]
fn merging_mods_does_nothing_without_a_mods_folder() {
    let s = Scratch::new("nomods");
    let mut l = listing("x", Location::History, vec![item("a", ItemKind::File)]);
    merge_mods(s.path(), &mut l);
    assert_eq!(l.items.len(), 1);
    assert_eq!(l.items[0].mark, None);
}

#[test]
fn red_dead_mods_are_merged_into_archive_folders_only() {
    let s = Scratch::new("rdr2");
    let game = s.path().join("game");
    s.write("game/RDR2.exe", b"");
    s.write("game/update_4.rpf", b"archive");
    s.write("game/lml/replace/update_4/x64/data/old.ymt", b"12345");
    s.write("game/lml/replace/update_4/x64/data/added.ymt", b"1");
    let mut l = listing("update_4.rpf/x64/data", Location::History, vec![item("old.ymt", ItemKind::Resource)]);
    merge_lml(&game, &mut l);
    assert_eq!(l.items[0].mark, None, "a listing of the game's own folder is left alone");
    l.origin = Origin::Merged;
    merge_lml(&game, &mut l);
    let view: Vec<_> = l.items.iter().map(|i| (i.name.as_str(), i.size, i.mark)).collect();
    assert_eq!(view, [("old.ymt", 5, Some(Mark::Replaced)), ("added.ymt", 1, Some(Mark::New))]);
    let mut root = listing("", Location::History, vec![item("update_4.rpf", ItemKind::Archive)]);
    root.origin = Origin::Merged;
    merge_lml(&game, &mut root);
    assert_eq!(root.items.len(), 1);
}

#[test]
fn the_tree_starts_with_the_folders_then_the_archives_of_the_game() {
    let s = game_folder();
    let tree = Tree::build(&game_path(&s), None, false);
    let top: Vec<_> = tree.nodes.iter().map(|n| (n.name.as_str(), n.kind, n.depth)).collect();
    assert_eq!(top, [("mods", ItemKind::Dir, 0), ("common.rpf", ItemKind::Archive, 0)]);
    assert!(tree.nodes.iter().all(|n| n.expandable && !n.expanded));
}

#[test]
fn the_mods_view_tree_has_no_mods_folder_but_its_new_folders() {
    let s = game_folder();
    let tree = Tree::build(&game_path(&s), None, true);
    assert_eq!(tree.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["x64", "common.rpf"]);
}

#[test]
fn toggling_a_node_expands_and_collapses_its_containers() {
    let s = game_folder();
    let game = game_path(&s);
    let mut tree = Tree::build(&game, None, false);
    tree.toggle(1, &game, None, false);
    let view: Vec<_> = tree.nodes.iter().map(|n| (n.vpath.as_str(), n.depth, n.expanded)).collect();
    assert_eq!(
        view,
        [
            ("mods", 0, false),
            ("common.rpf", 0, true),
            ("common.rpf/data", 1, false),
            ("common.rpf/textures", 1, false),
            ("common.rpf/inner.rpf", 1, false),
        ]
    );
    let arrows: Vec<bool> = tree.nodes[2..].iter().map(|n| n.expandable).collect();
    assert_eq!(arrows, [false, false, true], "folders without folders or archives in them show no arrow");
    tree.toggle(3, &game, None, false);
    assert_eq!(tree.nodes.len(), 5, "a folder without sub-containers stays as it is");
    assert!(!tree.nodes[3].expandable && !tree.nodes[3].expanded);
    tree.toggle(1, &game, None, false);
    assert_eq!(tree.nodes.len(), 2);
    assert!(!tree.nodes[1].expanded);
}

#[test]
fn children_read_elsewhere_expand_their_node_once() {
    let s = game_folder();
    let game = game_path(&s);
    let mut tree = Tree::build(&game, None, false);
    let (vpath, depth) = tree.to_expand(1).expect("the archive can be expanded");
    assert_eq!((vpath.as_str(), depth), ("common.rpf", 1));
    let children = read_children(&game, &vpath, depth, None, false);
    assert!(tree.insert_children(&vpath, children.clone()));
    assert_eq!(tree.nodes.len(), 5);
    assert_eq!(tree.to_expand(1), None, "expanded already");
    assert!(!tree.insert_children(&vpath, children), "a second answer is not shown twice");
    assert!(!tree.insert_children("gone.rpf", Vec::new()));
    assert!(tree.collapse_if_expanded(1));
    assert!(!tree.collapse_if_expanded(1));
    assert_eq!(tree.nodes.len(), 2);
}

#[test]
fn revealing_a_path_expands_its_ancestors() {
    let s = game_folder();
    let game = game_path(&s);
    let mut tree = Tree::build(&game, None, false);
    let idx = tree.reveal("common.rpf/inner.rpf/deep", &game, None, false).expect("deep is shown");
    assert_eq!(tree.nodes[idx].vpath, "common.rpf/inner.rpf/deep");
    assert_eq!(tree.nodes[idx].depth, 2);
    assert!(tree.nodes.iter().any(|n| n.vpath == "common.rpf/data"));
    assert_eq!(tree.reveal("COMMON.RPF", &game, None, false), Some(1));
    assert_eq!(tree.reveal("common.rpf/missing", &game, None, false), None);
    assert_eq!(tree.reveal("", &game, None, false), None);
}

#[test]
fn listing_a_texture_pool_that_is_not_a_pool_fails() {
    let s = Scratch::new("pool");
    fs::create_dir_all(s.path().join("a")).unwrap();
    s.write("a/pool.ttpf", b"junk");
    assert!(
        matches!(error(list(s.path(), "a/pool.ttpf", None, false)), RpfError::BadResource { path, .. } if path == "a/pool.ttpf")
    );
    assert!(matches!(error(list(s.path(), "a/pool.ttpf/000000-000063", None, false)), RpfError::BadResource { .. }));
}

#[test]
fn a_loose_gta5_dictionary_opens_like_one_in_an_archive() {
    let s = game_folder();
    s.write("game/stream/hat.ytd", &ytd_bytes());
    s.write("game/stream/fake.ytd", b"not a resource");
    let (l, _) = list_in(&game_path(&s), "stream");
    assert_eq!(find(&l, "hat.ytd").kind, ItemKind::Resource);
    assert_eq!(find(&l, "fake.ytd").kind, ItemKind::File);
    let (l, _) = list_in(&game_path(&s), "stream/hat.ytd");
    assert!(matches!(l.location, Location::Textures { read_only: true, .. }));
    assert!(is_loose_textures(&l));
    assert_eq!(names(&l), ["alpha", "beta"]);
}
