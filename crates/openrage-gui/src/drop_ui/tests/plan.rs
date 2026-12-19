//! Which choices a drop offers for which place, and where they copy to.

use super::super::*;
use crate::util::test_support::*;
use rage_core::game::Gta5Edition;

const GTA5: GameKind = GameKind { overlay: "mods", game: Game::Gta5(Gta5Edition::Legacy), writes_in_game: false };

fn folder(rel: &str, in_overlay: bool) -> Place {
    Place::Folder { rel: rel.into(), in_overlay }
}

fn archive(vpath: &str, in_overlay: bool) -> Place {
    Place::Archive { vpath: vpath.into(), in_overlay }
}

fn to_folder(root: LooseRoot, rel: &str) -> Result<Target, String> {
    Ok(Target::Folder { root, rel: rel.into() })
}

fn to_archive(vpath: &str) -> Result<Target, String> {
    Ok(Target::Archive { vpath: vpath.into(), in_game: false })
}

fn to_game_archive(vpath: &str) -> Result<Target, String> {
    Ok(Target::Archive { vpath: vpath.into(), in_game: true })
}

fn place_at(vpath: &str, location: Location, origin: Origin) -> Result<Place, &'static str> {
    place_of(&Listing { origin, ..listing(vpath, location, Vec::new()) }, "mods")
}

#[test]
fn a_path_in_the_overlay_folder_is_found_by_its_segments() {
    assert_eq!(strip_overlay("mods/x64/data", "mods").as_deref(), Some("x64/data"));
    assert_eq!(strip_overlay("MODS", "mods").as_deref(), Some(""));
    assert_eq!(strip_overlay("modsx/a", "mods"), None);
    assert_eq!(strip_overlay("x64/mods", "mods"), None);
    assert_eq!(strip_overlay("lml/Replace/update_4/x", "lml/replace").as_deref(), Some("update_4/x"));
    assert_eq!(strip_overlay("lml/other", "lml/replace"), None);
    assert_eq!(strip_overlay("lml", "lml/replace"), None);
}

#[test]
fn a_folder_on_disk_is_a_place_in_the_game_or_in_the_overlay_folder() {
    let disk = || Location::Disk(PathBuf::new());
    assert_eq!(place_at("x64/data", disk(), Origin::Base), Ok(folder("x64/data", false)));
    assert_eq!(place_at("x64", disk(), Origin::Merged), Ok(folder("x64", false)));
    assert_eq!(place_at("", disk(), Origin::Merged), Ok(folder("", false)));
    assert_eq!(place_at("newdlc", disk(), Origin::Mods), Ok(folder("newdlc", true)), "only in the mods folder");
    assert_eq!(place_at("mods/x64", disk(), Origin::Base), Ok(folder("x64", true)), "browsed into mods");
    assert_eq!(place_at("a.ttpf", disk(), Origin::Base), Err("Texture pools cannot be changed."));
}

#[test]
fn an_archive_folder_is_a_place_in_the_game_or_in_its_copy() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf/data");
    let place = with_app(|a| place_of(a.listing.as_ref().unwrap(), "mods"));
    assert_eq!(place, Ok(archive("common.rpf/data", false)));
    with_app(|a| a.listing.as_mut().unwrap().origin = Origin::Mods);
    assert_eq!(with_app(|a| place_of(a.listing.as_ref().unwrap(), "mods")), Ok(archive("common.rpf/data", true)));
    with_app(|a| a.listing.as_mut().unwrap().vpath = "mods/common.rpf/data".into());
    assert_eq!(with_app(|a| place_of(a.listing.as_ref().unwrap(), "mods")), Ok(archive("common.rpf/data", true)));
}

#[test]
fn lists_that_are_not_folders_take_no_drop() {
    let none = Err("Drop files on a folder, or on a folder inside an archive.");
    assert_eq!(place_at("!history", Location::History, Origin::Base), none);
    assert_eq!(place_at("!mods", Location::Changes { summary: String::new() }, Origin::Base), none);
    assert_eq!(
        place_at("?adder", Location::Search { query: "adder".into(), summary: String::new() }, Origin::Base),
        none
    );
}

#[test]
fn a_game_folder_offers_both_choices() {
    let o = offer(&GTA5, &folder("x64/data", false), "mods/x64/data");
    assert_eq!(o.here, Choice { shown: "x64/data".into(), target: to_folder(LooseRoot::Game, "x64/data") });
    assert_eq!(o.mods, Choice { shown: "mods/x64/data".into(), target: to_folder(LooseRoot::Overlay, "x64/data") });
    assert_eq!(offer(&GTA5, &folder("", false), "mods").here.shown, "the game folder");
}

#[test]
fn a_folder_in_the_overlay_folder_is_copied_into_there() {
    let o = offer(&GTA5, &folder("x64", true), "mods/x64");
    assert_eq!(o.here, Choice { shown: "mods/x64".into(), target: to_folder(LooseRoot::Overlay, "x64") });
    assert_eq!(o.mods.target, Err("This place is already in the mods folder.".into()));
}

#[test]
fn rdr2_has_no_overlay_for_loose_files() {
    let rdr2 = GameKind { overlay: "lml/replace", game: Game::Rdr2, writes_in_game: false };
    let o = offer(&rdr2, &folder("x64", false), "lml/replace/x64");
    assert_eq!(o.here.target, to_folder(LooseRoot::Game, "x64"));
    assert_eq!(o.mods.target, Err("Red Dead Redemption 2 loads only files of its archives from lml/replace.".into()));
    let o = offer(&rdr2, &archive("update_4.rpf/x64", false), "lml/replace/update_4/x64");
    assert_eq!(o.mods.target, to_archive("update_4.rpf/x64"), "files of its archives go to lml/replace");
}

#[test]
fn a_game_archive_can_be_changed_in_place_or_through_its_copy() {
    let o = offer(&GTA5, &archive("common.rpf/data", false), "mods/common.rpf/data");
    assert_eq!(o.here, Choice { shown: "common.rpf/data".into(), target: to_game_archive("common.rpf/data") });
    assert_eq!(o.mods, Choice { shown: "mods/common.rpf/data".into(), target: to_archive("common.rpf/data") });
}

#[test]
fn an_archive_copy_in_the_overlay_folder_is_changed_here() {
    let o = offer(&GTA5, &archive("common.rpf/data", true), "mods/common.rpf/data");
    assert_eq!(o.here, Choice { shown: "mods/common.rpf/data".into(), target: to_archive("common.rpf/data") });
    assert!(o.mods.target.is_err());
}

#[test]
fn gta_four_writing_into_the_game_changes_its_archive_with_the_original_kept() {
    let gta4 = GameKind { overlay: "update", game: Game::Gta4, writes_in_game: true };
    let o = offer(&gta4, &archive("pc/models.img", false), "update/pc/models.img");
    assert_eq!(o.here, Choice { shown: "pc/models.img".into(), target: to_game_archive("pc/models.img") });
    assert_eq!(
        o.mods.target,
        Err("Changes go into the game files now; lock editing and unlock it again to write into the update folder."
            .into())
    );
}

#[test]
fn the_mods_path_of_a_place_is_shown_relative_to_the_game() {
    let s = game_folder();
    let game = game_path(&s);
    assert_eq!(mods_shown(&game, &folder("x64/data", false), "mods"), "mods/x64/data");
    assert_eq!(mods_shown(&game, &folder("X64", true), "mods"), "mods/x64", "the folder's own casing");
    assert_eq!(mods_shown(&game, &folder("", false), "mods"), "mods");
    assert_eq!(mods_shown(&game, &archive("common.rpf/data", false), "mods"), "mods/common.rpf/data");
    let rdr2 = Scratch::new("drop-rdr2");
    rdr2.write("game/RDR2.exe", b"");
    rdr2.write("game/update_4.rpf", b"");
    let game = rdr2.path().join("game");
    let place = archive("update_4.rpf/x64/data", false);
    assert_eq!(mods_shown(&game, &place, "lml/replace"), "lml/replace/update_4/x64/data");
    assert_eq!(mods_shown(&game, &folder("x64", false), "lml/replace"), "lml/replace/x64");
    assert_eq!(mods_shown(&game, &archive("other/a.txt", false), "lml/replace"), "lml/replace", "no archive");
}

#[test]
fn the_files_of_one_drop_from_another_application_are_collected() {
    let mut batch = DropBatch::default();
    assert!(batch.push("a".into()), "the first file starts a drop");
    assert!(!batch.push("b".into()));
    assert_eq!(batch.take(), [PathBuf::from("a"), PathBuf::from("b")]);
    assert!(batch.take().is_empty());
    assert!(batch.push("c".into()), "the next file starts the next drop");
}

#[test]
fn watching_for_drops_from_other_applications_does_nothing_without_winit() {
    install_app(None);
    let ui = headless();
    crate::os_events::watch(&ui);
    assert!(!ui.get_drop_visible());
}
