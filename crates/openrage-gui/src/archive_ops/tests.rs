use super::*;
use crate::util::test_support::*;

fn select(name: &str) {
    let i = index_of(name);
    with_app(|a| a.selected = Some(i));
}

#[test]
fn a_name_is_valid_without_separators_colons_and_dots_only() {
    for ok in ["a", "new folder", "x.ydr", "..a", "a.."] {
        assert!(valid_name(ok), "{ok}");
    }
    for bad in ["", ".", "..", "a/b", "a\\b", "c:d", "/", "x:"] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn the_selected_entry_of_an_archive_folder_has_its_full_path() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf/data");
    assert_eq!(selected_entry(), None);
    select("hello.txt");
    assert_eq!(selected_entry(), Some(("common.rpf/data/hello.txt".to_owned(), "hello.txt".to_owned())));
}

#[test]
fn nothing_outside_an_archive_can_be_edited() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "");
    select("readme.txt");
    assert_eq!(selected_entry(), None);
}

#[test]
fn every_entry_of_a_gta_four_image_can_be_edited_unless_it_was_removed() {
    let s = Scratch::new("gta4sel");
    img_bytes(&s, &[("b.txt", b"xyz")]);
    let game = s.path().join("game");
    install_app(Some(&game));
    open_listing(&game, "pc/models.img");
    select("b.txt");
    assert_eq!(selected_entry(), Some(("pc/models.img/b.txt".to_owned(), "b.txt".to_owned())));
    with_app(|a| a.listing.as_mut().unwrap().items[0].mark = Some(Mark::Removed));
    assert_eq!(selected_entry(), None);
}

#[test]
fn a_plain_game_writes_into_the_mods_folder() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    assert_eq!(overlay_name(), "mods");
    assert!(!writes_in_game());
    assert_eq!(write_folder(), "mods");
    assert_eq!(overlay_note(), None);
    assert!(kept_originals().is_empty());
}

#[test]
fn the_overlay_folder_follows_the_game() {
    let s = Scratch::new("rdr2name");
    s.write("game/RDR2.exe", b"");
    install_app(Some(&s.path().join("game")));
    assert_eq!(overlay_name(), "lml/replace");
    assert_eq!(write_folder(), "lml/replace");
    install_app(None);
    assert_eq!(overlay_name(), "mods");
    assert!(!writes_in_game());
}

#[test]
fn the_write_target_is_shown_in_the_window() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    ui.set_write_in_game(true);
    ui.set_can_write_in_game(false);
    show_write_target(&ui);
    // GTA V may write into its own files when chosen; until then changes go into the mods folder.
    assert!(!ui.get_write_in_game() && ui.get_can_write_in_game());
}

#[test]
fn originals_kept_in_the_mods_folder_are_listed() {
    let s = game_folder();
    s.write("game/mods/.openrage/originals/pc/data/a.dat", b"orig");
    s.write("game/mods/.openrage/originals/b.dat", b"orig");
    install_app(Some(&game_path(&s)));
    assert_eq!(kept_originals(), ["b.dat", "pc/data/a.dat"]);
}

#[test]
fn the_undo_button_shows_the_newest_change() {
    let s = game_folder();
    let mods = game_path(&s).join("mods");
    install_app(Some(&game_path(&s)));
    let ui = headless();
    refresh_undo(&ui);
    assert!(!ui.get_can_undo());
    assert_eq!(ui.get_undo_label(), "");
    let journal = openrage_app::journal::Journal::new(&mods);
    journal.record_created("a.rpf", "Created a.rpf").unwrap();
    journal.record_created("b.rpf", "Created b.rpf").unwrap();
    refresh_undo(&ui);
    assert!(ui.get_can_undo());
    assert_eq!(ui.get_undo_label(), "Created b.rpf");
}

#[test]
fn a_prompt_asks_for_a_value_and_remembers_what_it_is_for() {
    install_app(None);
    let ui = headless();
    open_prompt(&ui, Prompt::NewFolder { dir: "a.rpf".into() }, "New folder", "name");
    assert_eq!((ui.get_prompt_title(), ui.get_prompt_value()), ("New folder".into(), "name".into()));
    assert!(ui.get_prompt_visible());
    assert!(matches!(with_app(|a| a.prompt.clone()), Some(Prompt::NewFolder { dir }) if dir == "a.rpf"));
}

#[test]
fn an_invalid_name_keeps_the_prompt_open_and_says_so() {
    install_app(None);
    let ui = headless();
    open_prompt(&ui, Prompt::Rename { vpath: "a.rpf/x".into() }, "Rename", "x");
    prompt_accepted(&ui, "a/b");
    assert_eq!(ui.get_status(), "\"a/b\" is not a valid name.");
    assert!(ui.get_prompt_visible());
    assert!(with_app(|a| a.prompt.is_some()));
}

#[test]
fn an_accepted_name_closes_the_prompt_and_uses_it_up() {
    install_app(None);
    let ui = headless();
    open_prompt(&ui, Prompt::Rename { vpath: "a.rpf/x".into() }, "Rename", "x");
    prompt_accepted(&ui, "y");
    assert!(!ui.get_prompt_visible());
    assert!(with_app(|a| a.prompt.is_none()));
    assert!(!ui.get_busy(), "nothing is open, so nothing is written");
}

#[test]
fn an_accepted_name_without_a_prompt_only_closes_the_dialog() {
    install_app(None);
    let ui = headless();
    ui.set_prompt_visible(true);
    prompt_accepted(&ui, "y");
    assert!(!ui.get_prompt_visible());
}

#[test]
fn archive_operations_need_an_open_folder() {
    install_app(None);
    let ui = headless();
    run_archive_ops(&ui, vec![("a.rpf/x".into(), OpTarget::Op(Op::Remove))], "Deleted x".into(), None);
    assert!(!ui.get_busy());
}

#[test]
fn deleting_or_replacing_without_a_selected_entry_does_nothing() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    open_listing(&game_path(&s), "common.rpf/data");
    archive_delete(&ui);
    archive_replace(&ui);
    assert!(!ui.get_busy());
    assert_eq!(ui.get_status(), "");
}

#[test]
fn importing_needs_a_folder_inside_an_archive() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    archive_import(&ui, None);
    assert_eq!(ui.get_status(), "Open a folder inside an archive to import files.");
    ui.set_status("".into());
    open_listing(&game_path(&s), "");
    archive_import(&ui, Some(vec![PathBuf::from("x")]));
    assert_eq!(ui.get_status(), "Open a folder inside an archive to import files.");
}

#[test]
fn particle_textures_cannot_be_changed() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    open_listing(&game_path(&s), "common.rpf/textures/test.ytd");
    with_app(|a| {
        let listing = a.listing.as_mut().unwrap();
        listing.vpath = "common.rpf/textures/test.ypt".into();
        if let Location::Textures { read_only, .. } = &mut listing.location {
            *read_only = true;
        }
    });
    edit_texture(&ui, TextureAction::Remove);
    assert_eq!(
        ui.get_status(),
        "Textures inside particle dictionaries (.ypt) can be viewed and extracted, not changed yet."
    );
    with_app(|a| a.listing.as_mut().unwrap().vpath = "stream/hat.ytd".into());
    edit_texture(&ui, TextureAction::Remove);
    assert_eq!(ui.get_status(), "Textures of loose files can be viewed and extracted, not changed yet.");
}

#[test]
fn replacing_or_removing_a_texture_needs_a_selected_one() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    open_listing(&game_path(&s), "common.rpf/textures/test.ytd");
    edit_texture(&ui, TextureAction::Replace);
    assert_eq!(ui.get_status(), "Select a texture first.");
    ui.set_status("".into());
    edit_texture(&ui, TextureAction::Remove);
    assert_eq!(ui.get_status(), "Select a texture first.");
}

#[test]
fn the_texture_bar_lists_become_import_options() {
    use openrage_app::textures::ImportSize;
    use rage_formats::texture::encode::Codec;
    let options = texture_edit::options_for(0, 0);
    assert_eq!((options.codec, options.size), (None, None));
    let options = texture_edit::options_for(6, 1);
    assert_eq!((options.codec, options.size), (Some(Codec::Bc7), Some(ImportSize::Same)));
    let options = texture_edit::options_for(3, 4);
    assert_eq!((options.codec, options.size), (Some(Codec::Bc3), Some(ImportSize::Pixels(512, 512))));
    let options = texture_edit::options_for(99, 99);
    assert_eq!((options.codec, options.size), (None, None));
}

#[test]
fn a_picture_becomes_an_edit_for_the_open_dictionary() {
    let s = game_folder();
    let game = game_path(&s);
    let picture = game.join("picture.png");
    let rgba = [200u8, 40, 90, 255].repeat(20 * 12);
    std::fs::write(&picture, rage_formats::png(20, 12, &rgba).unwrap()).unwrap();
    let options = texture_edit::options_for(3, 3);
    let edit =
        texture_edit::edit_from_file(&game, None, "common.rpf/textures/test.ytd", "alpha", &picture, &options).unwrap();
    let rage_formats::ytd_write::Edit::Set(t) = edit else { panic!("expected a texture") };
    assert_eq!((t.name.as_str(), t.width, t.height), ("alpha", 256, 256));
    assert_eq!(t.format, rage_formats::texture::Format::BC3_UNORM);
}

#[test]
fn texture_edits_outside_a_dictionary_do_nothing() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    open_listing(&game_path(&s), "common.rpf/data");
    edit_texture(&ui, TextureAction::Replace);
    export_textures(&ui, true);
    assert_eq!(ui.get_status(), "");
    assert!(!ui.get_busy());
}

#[test]
fn deleting_one_entry_or_several_is_one_change_named_after_it() {
    assert!(delete_ops(Vec::new()).is_none());
    let (ops, what) = delete_ops(vec![("a.rpf/x".into(), "x".into())]).unwrap();
    assert_eq!((ops.len(), what.as_str()), (1, "Deleted x"));
    let (ops, what) = delete_ops(vec![("a.rpf/x".into(), "x".into()), ("a.rpf/y".into(), "y".into())]).unwrap();
    assert_eq!(what, "Deleted 2 items");
    assert!(ops.iter().all(|(_, op)| matches!(op, OpTarget::Op(Op::Remove))));
    assert_eq!(ops.iter().map(|(v, _)| v.as_str()).collect::<Vec<_>>(), ["a.rpf/x", "a.rpf/y"]);
}

#[test]
fn the_marked_entries_are_picked_and_otherwise_the_selected_one() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    open_listing(&game_path(&s), "common.rpf/data");
    assert!(picked_entries().is_empty());
    select("hello.txt");
    assert_eq!(picked_entries(), [("common.rpf/data/hello.txt".to_owned(), "hello.txt".to_owned())]);
    crate::marks::mark_all(&ui);
    let mut names: Vec<String> = picked_entries().into_iter().map(|(_, n)| n).collect();
    names.sort();
    assert_eq!(names, ["config.xml", "hello.txt"]);
}

/// The names of the entries a folder of the game shows (with the mods folder applied), removed ones left out.
fn shown(game: &Path, vpath: &str) -> Vec<String> {
    let (listing, _) = browser::list(game, vpath, None, true).expect("listing");
    let mut names: Vec<String> =
        listing.items.into_iter().filter(|i| i.mark != Some(Mark::Removed)).map(|i| i.name).collect();
    names.sort();
    names
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn deleting_marked_entries_is_one_journal_step_that_undo_takes_back() {
    let s = game_folder();
    let game = game_path(&s);
    // Already in the mods folder: copying it there on the first change would be a step of its own.
    s.write("game/mods/common.rpf", &sample_archive());
    install_app(Some(&game));
    let ui = headless();
    crate::callbacks::wire_archive(&ui);
    navigate_now(&ui, "common.rpf", true);
    ui.set_edit_mode(true);
    crate::marks::mark_all(&ui);
    let marked = ui.get_marked_count();
    assert!(marked > 2, "folders and files are marked");
    crate::callbacks::row_action(&ui, 0, "delete");
    let journal = openrage_app::journal::Journal::new(&game.join("mods"));
    wait_until("the journal", || journal.entries().is_ok_and(|e| !e.is_empty()));
    let entries = journal.entries().unwrap();
    assert_eq!(entries.len(), 1, "one change for all of them");
    assert_eq!(entries[0].description, format!("Deleted {marked} items"));
    wait_until("the deleted entries", || shown(&game, "common.rpf").is_empty());

    start_undo(&ui);
    wait_until("undo", || journal.entries().is_ok_and(|e| e.is_empty()));
    assert_eq!(shown(&game, "common.rpf"), ["data", "inner.rpf", "sounds.awc", "textures"]);
    assert_eq!(shown(&game, "common.rpf/data"), ["config.xml", "hello.txt"]);
}
