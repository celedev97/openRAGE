use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::support::{item, listing, open_archive};
use crate::browser::{ItemKind, Listing, Location, Mark};
use crate::preview::*;
use crate::test_env::{Scratch, fresh_app};
use crate::{Rpf7, with_app};

fn game() -> Option<PathBuf> {
    Some(PathBuf::from("game"))
}

fn virtual_parts(source: Option<PreviewSource>) -> (PathBuf, String, Option<String>, bool) {
    match source {
        Some(PreviewSource::Virtual { game_dir, vpath, query, overlay }) => (game_dir, vpath, query, overlay),
        other => panic!("expected a virtual source, got {}", other.is_some()),
    }
}

#[test]
fn the_history_has_nothing_to_preview() {
    let l = listing("", Location::History, vec![item("a.txt", ItemKind::File)]);
    assert!(preview_source(&l, &l.items[0], 0, &game(), false).is_none());
}

#[test]
fn a_file_removed_by_a_mod_previews_the_original_from_its_folder() {
    let mut removed = item("old.txt", ItemKind::File);
    removed.mark = Some(Mark::Removed);
    let l = listing("x/y", Location::Disk("d".into()), vec![removed]);
    let parts = virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false));
    assert_eq!(parts, (PathBuf::from("game"), "x/y/old.txt".to_owned(), None, false));
}

#[test]
fn a_removed_search_hit_uses_its_own_path() {
    let mut removed = item("old.txt", ItemKind::File);
    removed.mark = Some(Mark::Removed);
    removed.vpath = Some("deep/old.txt".into());
    let l = listing("", Location::Search { query: "q".into(), summary: String::new() }, vec![removed]);
    let parts = virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false));
    assert_eq!(parts.1, "deep/old.txt");
    assert!(!parts.3);
}

#[test]
fn without_a_game_folder_virtual_items_have_no_source() {
    let l = listing("", Location::Changes { summary: String::new() }, vec![item("a.txt", ItemKind::File)]);
    assert!(preview_source(&l, &l.items[0], 0, &None, false).is_none());
    assert!(virtual_source(&None, "a".into(), None, false).is_none());
}

#[test]
fn a_change_is_previewed_through_the_mods_overlay() {
    let mut it = item("a.txt", ItemKind::File);
    it.vpath = Some("p/a.txt".into());
    let l = listing("", Location::Changes { summary: String::new() }, vec![it, item("b.txt", ItemKind::File)]);
    assert_eq!(virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false)).1, "p/a.txt");
    assert!(virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false)).3);
    assert_eq!(virtual_parts(preview_source(&l, &l.items[1], 1, &game(), false)).1, "");
}

#[test]
fn a_text_search_hit_carries_the_query_for_the_matching_line() {
    let mut it = item("a.txt", ItemKind::File);
    it.vpath = Some("p/a.txt".into());
    it.info = "text".into();
    let l = listing("", Location::Search { query: "needle".into(), summary: String::new() }, vec![it]);
    let (_, vpath, query, overlay) = virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false));
    assert_eq!((vpath.as_str(), query.as_deref(), overlay), ("p/a.txt", Some("needle"), false));
}

#[test]
fn a_text_hit_of_a_hash_query_shows_the_hash_in_the_game_s_notation() {
    let mut it = item("a.txt", ItemKind::File);
    it.info = "text".into();
    let l = listing("", Location::Search { query: "0x1234abcd".into(), summary: String::new() }, vec![it]);
    let (_, _, query, _) = virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false));
    assert_eq!(query.as_deref(), Some("0x1234ABCD"));
}

#[test]
fn a_name_search_hit_has_no_query() {
    let mut it = item("a.txt", ItemKind::File);
    it.info = "name".into();
    let l = listing("", Location::Search { query: "a".into(), summary: String::new() }, vec![it]);
    assert_eq!(virtual_parts(preview_source(&l, &l.items[0], 0, &game(), false)).2, None);
}

#[test]
fn a_texture_row_previews_the_texture_at_its_index() {
    let dict = Arc::new(super::loading::dictionary(&["a".into(), "b".into()]));
    let l = listing(
        "",
        Location::Textures { dict, read_only: false },
        vec![item("a", ItemKind::Texture), item("b", ItemKind::Texture)],
    );
    match preview_source(&l, &l.items[1], 1, &None, false) {
        Some(PreviewSource::Texture(_, 1)) => {}
        _ => panic!("expected the second texture"),
    }
}

#[test]
fn a_disk_file_or_archive_is_read_from_its_folder_and_a_folder_is_not() {
    let l = listing("", Location::Disk("dir".into()), vec![]);
    let at = |name: &str, kind| disk_source(std::path::Path::new("dir"), &item(name, kind));
    assert!(
        matches!(at("a.rpf", ItemKind::Archive), Some(PreviewSource::DiskArchive(p)) if p == PathBuf::from("dir").join("a.rpf"))
    );
    assert!(
        matches!(at("a.txt", ItemKind::File), Some(PreviewSource::DiskFile(p)) if p == PathBuf::from("dir").join("a.txt"))
    );
    assert!(at("sub", ItemKind::Dir).is_none());
    assert!(matches!(at("a.ytd", ItemKind::Resource), Some(PreviewSource::DiskFile(_))));
    let it = item("a.txt", ItemKind::File);
    assert!(matches!(preview_source(&l, &it, 0, &None, false), Some(PreviewSource::DiskFile(_))));
}

#[test]
fn an_archive_entry_is_previewed_through_its_archive() {
    let dir = Scratch::new("sources-archive");
    let (_, rpf) = open_archive(&dir, "a.rpf", &[("x.txt", b"x")]);
    let id = rpf.find_child(Rpf7::ROOT, "x.txt").expect("entry");
    let mut it = item("x.txt", ItemKind::File);
    it.entry = Some(id);
    let location = Location::Archive(Arc::clone(&rpf), Rpf7::ROOT);
    assert!(matches!(archive_source(&location, Some(id), &it), Some(PreviewSource::Entry(_, i)) if i == id));
    assert!(archive_source(&location, None, &it).is_none());
    let folder = item("sub", ItemKind::Dir);
    assert!(archive_source(&location, Some(id), &folder).is_none());
    let l = listing("", location, vec![it]);
    assert!(matches!(preview_source(&l, &l.items[0], 0, &None, false), Some(PreviewSource::Entry(..))));
}

#[test]
fn a_gta4_entry_is_found_by_name_in_its_folder() {
    let dir = Scratch::new("sources-gta4");
    let path = super::support::write_img(&dir, "g.img", &[("hello.txt", b"hi")]);
    let a = Arc::new(rage_rpf::Gta4Archive::open_default(&path).expect("opens"));
    let location = Location::Gta4(Arc::clone(&a), rage_rpf::Gta4Archive::ROOT);
    assert!(matches!(
        archive_source(&location, None, &item("hello.txt", ItemKind::File)),
        Some(PreviewSource::Gta4(..))
    ));
    assert!(archive_source(&location, None, &item("absent.txt", ItemKind::File)).is_none());
}

#[test]
fn a_location_without_files_has_no_archive_source() {
    assert!(archive_source(&Location::History, None, &item("a.txt", ItemKind::File)).is_none());
}

fn special(name: &str, kind: ItemKind) -> Option<&'static str> {
    special_preview(&item(name, kind)).map(|s| match s {
        SpecialPreview::ClipDictionary => "clips",
        SpecialPreview::AudioContainer => "audio",
        SpecialPreview::AudioData => "audio data",
        SpecialPreview::Sound => "sound",
        SpecialPreview::Video => "video",
        SpecialPreview::Model => "model",
    })
}

#[test]
fn special_previews_are_chosen_by_name_and_kind() {
    assert_eq!(special("walk.ycd", ItemKind::Resource), Some("clips"));
    assert_eq!(special("music.awc", ItemKind::File), Some("audio"));
    assert_eq!(special("sounds.dat54.rel", ItemKind::File), Some("audio data"));
    assert_eq!(special("sounds.dat54.rel", ItemKind::Archive), None);
    assert_eq!(special("sound 1", ItemKind::Sound), Some("sound"));
    assert_eq!(special("intro.bik", ItemKind::File), Some("video"));
    assert_eq!(special("car.ydr", ItemKind::Resource), Some("model"));
    assert_eq!(special("notes.txt", ItemKind::File), None);
    assert_eq!(special("music.awc", ItemKind::Archive), None);
}

#[test]
fn a_removed_item_gets_no_special_preview() {
    for name in ["walk.ycd", "music.awc", "game.dat151.rel", "intro.bik", "car.ydr"] {
        let mut it = item(name, ItemKind::File);
        it.mark = Some(Mark::Removed);
        assert!(special_preview(&it).is_none(), "{name}");
    }
}

fn app_with(l: Listing, visible: Vec<usize>) {
    fresh_app();
    with_app(|a| {
        a.listing = Some(l);
        a.visible = visible;
        a.game_dir = Some(PathBuf::from("game"));
    });
}

#[test]
fn selecting_a_row_remembers_it_and_counts_a_new_preview_generation() {
    let mut second = item("b.txt", ItemKind::File);
    second.vpath = Some("deep/b.txt".into());
    app_with(listing("top", Location::Disk("dir".into()), vec![item("a.txt", ItemKind::File), second]), vec![1, 0]);
    let first = with_app(|a| select_state(a, 0)).expect("row 0");
    assert_eq!((first.item.name.as_str(), first.vpath.as_str(), first.generation), ("b.txt", "deep/b.txt", 1));
    assert!(matches!(first.source, Some(PreviewSource::DiskFile(_))));
    let next = with_app(|a| select_state(a, 1)).expect("row 1");
    assert_eq!((next.item.name.as_str(), next.vpath.as_str(), next.generation), ("a.txt", "top/a.txt", 2));
    assert_eq!(with_app(|a| (a.selected, a.preview_generation.load(Ordering::SeqCst))), (Some(0), 2));
}

#[test]
fn selecting_a_row_that_is_not_there_changes_nothing() {
    app_with(listing("", Location::Disk("dir".into()), vec![item("a.txt", ItemKind::File)]), vec![0]);
    assert!(with_app(|a| select_state(a, 3)).is_none());
    assert_eq!(with_app(|a| (a.selected, a.preview_generation.load(Ordering::SeqCst))), (None, 0));
    fresh_app();
    assert!(with_app(|a| select_state(a, 0)).is_none());
}

#[test]
fn only_a_file_without_a_dot_in_its_name_may_be_a_video() {
    app_with(
        listing(
            "",
            Location::Disk("dir".into()),
            vec![item("0001a2b3", ItemKind::File), item("a.txt", ItemKind::File), item("folder", ItemKind::Dir)],
        ),
        vec![0, 1, 2],
    );
    assert!(may_be_video(0));
    assert!(!may_be_video(1));
    assert!(!may_be_video(2));
    assert!(!may_be_video(9));
}

#[test]
fn a_disk_file_is_a_video_when_it_starts_with_the_bink_magic() {
    let dir = Scratch::new("sources-bink");
    let video = dir.write("v", b"BIKi\x00\x00\x00\x00");
    let video2 = dir.write("v2", b"KB2j\x00\x00\x00\x00");
    let almost = dir.write("a", b"BIK\x00\x00\x00\x00\x00");
    let other = dir.write("t", b"text data");
    let short = dir.write("s", b"BI");
    assert!(is_video_source(&PreviewSource::DiskFile(video)));
    assert!(is_video_source(&PreviewSource::DiskFile(video2)));
    assert!(!is_video_source(&PreviewSource::DiskFile(almost)));
    assert!(!is_video_source(&PreviewSource::DiskFile(other)));
    assert!(!is_video_source(&PreviewSource::DiskFile(short)));
    assert!(!is_video_source(&PreviewSource::DiskFile(dir.path().join("missing"))));
    assert!(!is_video_source(&PreviewSource::DiskArchive(dir.path().join("t"))));
}

#[test]
fn a_delivery_is_current_until_a_newer_selection_counts_up() {
    let counter = Arc::new(std::sync::atomic::AtomicU64::new(4));
    let delivery = Delivery { weak: slint::Weak::default(), counter: Arc::clone(&counter), generation: 4 };
    assert!(delivery.is_current());
    counter.fetch_add(1, Ordering::SeqCst);
    assert!(!delivery.is_current());
}
