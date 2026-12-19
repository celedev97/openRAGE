use slint::Model;

use super::super::*;
use crate::util::test_support::*;

fn listed(scratch: &Scratch, vpath: &str) -> Listing {
    browser::list(&game_path(scratch), vpath, None, false).map(|(l, _)| l).unwrap_or_else(|e| panic!("{e}"))
}

fn info(l: &Listing) -> FolderInfo {
    folder_info(l, "mods").expect("info")
}

fn rows_of(meta: &Meta) -> Vec<(&str, &str)> {
    meta.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

#[test]
fn a_folder_on_disk_shows_its_type_and_location() {
    let s = game_folder();
    let l = listed(&s, "");
    let (title, path, meta, icon) = info(&l);
    assert_eq!((title.as_str(), path.as_str(), icon.0), ("Game", "", "folder"));
    assert_eq!(rows_of(&meta), [("Type", "Folder"), ("On disk", game_path(&s).display().to_string().as_str())]);
}

#[test]
fn an_archive_folder_shows_the_archive_it_is_in() {
    let s = game_folder();
    let l = listed(&s, "common.rpf/data");
    let (title, path, meta, icon) = info(&l);
    assert_eq!((title.as_str(), path.as_str(), icon.0), ("data", "common.rpf/data", "folder-data"));
    let rows = rows_of(&meta);
    assert_eq!(rows[0], ("Type", "Inside an archive"));
    assert_eq!(rows[1].0, "Archive");
    assert!(rows[1].1.ends_with("common.rpf"), "{:?}", rows[1]);
    assert_eq!(rows[2].0, "Encryption");
    assert_eq!(rows[3].0, "Entries");
    assert_eq!(rows.len(), 4);
}

#[test]
fn an_archive_in_the_listing_of_the_root_uses_the_archive_icon() {
    let s = game_folder();
    let l = listed(&s, "common.rpf");
    assert_eq!(info(&l).3.0, "archive");
}

#[test]
fn a_replacement_in_mods_says_where_it_comes_from() {
    let s = game_folder();
    let mut l = listed(&s, "");
    l.origin = Origin::Mods;
    let meta = info(&l).2;
    assert_eq!(rows_of(&meta)[2], ("Source", "mods folder (replaces the game's version)"));
    l.origin = Origin::Merged;
    let meta = info(&l).2;
    assert_eq!(rows_of(&meta)[2], ("Source", "game folder merged with its mods counterpart"));
    l.origin = Origin::Base;
    assert_eq!(info(&l).2.len(), 2);
}

#[test]
fn the_overlay_folder_name_is_the_one_of_the_game() {
    let s = game_folder();
    let mut l = listed(&s, "");
    l.origin = Origin::Mods;
    let (_, _, meta, _) = folder_info(&l, "update").expect("info");
    assert_eq!(rows_of(&meta)[2].1, "update folder (replaces the game's version)");
}

#[test]
fn a_texture_dictionary_counts_its_textures() {
    let s = game_folder();
    let l = listed(&s, "common.rpf/textures/test.ytd");
    let (title, path, meta, icon) = info(&l);
    assert_eq!((title.as_str(), path.as_str(), icon.0), ("test.ytd", "common.rpf/textures/test.ytd", "texture"));
    assert_eq!(
        rows_of(&meta),
        [
            ("Type", "Texture dictionary"),
            ("Textures", "2"),
            (
                "",
                "Export to DDS… saves the textures as the game has them, with all mipmaps (Extract… does the same); \
                 Export to PNG… saves pictures.",
            ),
        ]
    );
}

#[test]
fn the_textures_of_a_model_are_described_as_such() {
    let s = game_folder();
    let dict = match browser::list(&game_path(&s), "common.rpf/textures/test.ytd", None, false) {
        Ok((l, _)) => match l.location {
            Location::Textures { dict, .. } => dict,
            _ => panic!("not textures"),
        },
        Err(e) => panic!("{e}"),
    };
    let model =
        listing("a.rpf/adder.ydr/textures", Location::Textures { dict: dict.clone(), read_only: false }, Vec::new());
    let (title, _, meta, _) = info(&model);
    assert_eq!(title, "adder.ydr — textures");
    let rows = rows_of(&meta);
    assert_eq!(rows[0], ("Type", "Textures inside a model"));
    assert_eq!(rows[1], ("Textures", "2"));
    assert!(rows[2].1.contains("The same size (or smaller) always fits"), "{}", rows[2].1);
    let gta4 = listing("a.img/car.wdr/textures", Location::Textures { dict, read_only: false }, Vec::new());
    assert!(rows_of(&info(&gta4).2)[2].1.contains("cannot be removed"));
}

#[test]
fn an_audio_container_counts_its_sounds() {
    let s = game_folder();
    let l = listed(&s, "common.rpf/sounds.awc");
    let (title, _, meta, icon) = info(&l);
    assert_eq!((title.as_str(), icon.0), ("sounds.awc", "audio"));
    assert_eq!(
        rows_of(&meta),
        [
            ("Type", "Audio container"),
            ("Sounds", "1"),
            ("", "Double-click a sound to play it; Extract… saves WAV files."),
        ]
    );
}

#[test]
fn a_search_shows_its_summary_as_a_note() {
    let l = listing("?adder", Location::Search { query: "adder".into(), summary: "3 hits".into() }, Vec::new());
    let (title, path, meta, icon) = info(&l);
    assert_eq!((title.as_str(), path.as_str(), icon.0), ("Search: adder", "", "search"));
    assert_eq!(rows_of(&meta), [("", "3 hits")]);
}

#[test]
fn the_mod_changes_show_their_summary() {
    let l = listing("!mods", Location::Changes { summary: "2 changes".into() }, Vec::new());
    let (title, _, meta, icon) = info(&l);
    assert_eq!((title.as_str(), icon.0), ("Mod changes", "folder"));
    assert_eq!(rows_of(&meta), [("", "2 changes")]);
}

#[test]
fn the_history_page_explains_itself_with_the_overlay_name() {
    let l = listing("!history", Location::History, Vec::new());
    let (title, _, meta, icon) = folder_info(&l, "update").expect("info");
    assert_eq!((title.as_str(), icon.0), ("History", "history"));
    assert_eq!(
        rows_of(&meta),
        [(
            "",
            "Every change OpenRAGE made to the update folder. Select a package entry to uninstall the whole package."
        )]
    );
}

#[test]
fn a_gta_four_image_is_described_with_its_counts() {
    let s = Scratch::new("gta4info");
    img_bytes(&s, &[("b.txt", b"xyz")]);
    let (l, _) = browser::list(&s.path().join("game"), "pc/models.img", None, false).unwrap_or_else(|e| panic!("{e}"));
    let meta = info(&l).2;
    let rows = rows_of(&meta);
    assert_eq!(rows[0], ("Type", "Inside a GTA IV archive"));
    assert_eq!(rows[1].0, "Archive");
    assert_eq!(rows[2], ("Format", "IMG3 (GTA IV)"));
    assert_eq!(rows[3], ("Encryption", "none"));
    assert_eq!(rows[4], ("Files", "1"));
    assert_eq!(rows[5], ("Resources", "0"));
    assert_eq!(rows[6].1, "Read-only. Extract… saves files as stored (resources as RSC5 files, like OpenIV).");
}

#[test]
fn places_that_show_their_own_panel_have_no_archive_rows() {
    assert!(archive_rows(&Location::History).is_empty());
    assert_eq!(grouped(1234), "1,234");
}

#[test]
fn the_folder_info_of_the_window_fills_the_panel_and_resets_the_preview() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    with_app(|a| a.listing = Some(listed(&s, "common.rpf/data")));
    ui.set_preview_text("old".into());
    ui.set_has_image(true);
    ui.set_model_mode(true);
    ui.set_model_textures(3);
    show_folder_info(&ui);
    assert_eq!((ui.get_info_title(), ui.get_location_title()), ("data".into(), "data".into()));
    assert_eq!(ui.get_info_path(), "common.rpf/data");
    assert_eq!(ui.get_info_rows().row_count(), 4);
    assert_eq!(ui.get_preview_text(), "");
    assert!(!ui.get_has_image() && !ui.get_model_mode() && !ui.get_preview_loading());
    assert_eq!(ui.get_model_textures(), 0);
}

#[test]
fn the_folder_info_stops_what_the_preview_played_and_drops_a_preview_still_on_its_way() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    with_app(|a| a.listing = Some(listed(&s, "common.rpf/data")));
    ui.set_audio_mode(true);
    ui.set_video_mode(true);
    ui.set_suggest_title("old".into());
    let before = with_app(|a| a.preview_generation.load(Ordering::SeqCst));
    show_folder_info(&ui);
    assert!(!ui.get_audio_mode() && !ui.get_video_mode());
    assert_eq!(ui.get_suggest_title(), "");
    assert!(with_app(|a| a.preview_generation.load(Ordering::SeqCst)) > before);
}

#[test]
fn the_folder_info_without_a_listing_is_empty() {
    install_app(None);
    let ui = headless();
    ui.set_info_title("old".into());
    show_folder_info(&ui);
    assert_eq!((ui.get_info_title(), ui.get_info_path()), ("".into(), "".into()));
    assert_eq!(ui.get_info_rows().row_count(), 0);
}
