//! OpenIV packages write into the mods folder, never into the game folder: new DLC packs
//! (`update\x64\dlcpacks\…`, `dlcpacks:/…`, any casing or slash), files inside archives named by a
//! top-level path (`update\update.rpf\common\data\dlclist.xml`) and new files of the game's data.

mod common;

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::path::Path;

use common::Scratch;
use openrage_app::oiv::Package;
use openrage_app::oiv::install::{install, preview, uninstall};
use rage_rpf::ArchiveWriter;
use rage_rpf::vfs::Node;

const DLCLIST: &[u8] =
    b"<SMandatoryPacksData>\n\t<Paths>\n\t\t<Item>dlcpacks:/mpbeach/</Item>\n\t</Paths>\n</SMandatoryPacksData>\n";

fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ArchiveWriter::new();
    for (name, data) in files {
        w.add_file(name, data.to_vec()).unwrap();
    }
    w.build().unwrap()
}

/// Gives this test binary its own config folder (the write target is a setting), before any
/// test reads it: every test starts with a fake game.
fn own_config() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let config = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("openrage-app-oiv-overlay-config-{}", std::process::id()));
        // SAFETY: runs once, before any test of this binary reads the environment; the other
        // tests wait in `call_once` until it is done.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", config) };
    });
}

fn fake_game(name: &str) -> Scratch {
    own_config();
    let game = Scratch::new(name);
    game.write("GTA5.exe", b"");
    game.write("update/update.rpf", &pack(&[("common/data/dlclist.xml", DLCLIST)]));
    game.write("update/x64/dlcpacks/existing/dlc.rpf", &pack(&[("setup2.xml", b"<old/>")]));
    game
}

fn package(content: &str, files: &[(&str, &[u8])]) -> Package {
    let assembly = format!(
        "<?xml version=\"1.0\"?><package version=\"2.2\" id=\"{{1}}\" target=\"Five\"><metadata><name>Car</name>\
         <version><major>1</major><minor>0</minor></version></metadata><content>{content}</content></package>"
    );
    let mut buf = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut buf);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("assembly.xml", options).unwrap();
    zip.write_all(assembly.as_bytes()).unwrap();
    for (name, data) in files {
        zip.start_file(format!("content/{name}"), options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    buf.set_position(0);
    Package::read(buf).unwrap()
}

/// Every file of the game folder outside the mods folder, with its content.
fn game_files(game: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p == root.join("mods") {
                continue;
            }
            if p.is_dir() {
                walk(&p, root, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(game, game, &mut out);
    out
}

fn read(game: &Path, vpath: &str) -> Option<Vec<u8>> {
    match rage_mods::resolve(game, vpath, None).ok()?.0 {
        Node::ArchiveFile(rpf, id) => rpf.read(id).ok(),
        Node::PlainFile(p) => std::fs::read(p).ok(),
        _ => None,
    }
}

/// Installs `content`, checks that the game folder did not change and that uninstalling removes
/// everything the package put into the mods folder.
fn install_untouched(name: &str, content: &str, files: &[(&str, &[u8])], check: impl FnOnce(&Path)) {
    let game = fake_game(name);
    let before = game_files(game.path());
    let pkg = package(content, files);
    let plan = preview(game.path(), None, &pkg).unwrap();
    assert!(plan.blockers.is_empty(), "{:?}", plan.blockers);
    assert!(
        plan.steps.iter().all(|s| !s.detail.contains("game folder")),
        "nothing is planned for the game folder: {:?}",
        plan.steps
    );
    install(game.path(), None, &pkg).unwrap();
    assert_eq!(game_files(game.path()), before, "the game folder is untouched");
    check(game.path());
    uninstall(game.path(), "Car 1.0").unwrap();
    assert_eq!(game_files(game.path()), before);
    let left: Vec<String> =
        game_files(&game.join("mods")).into_keys().filter(|k| !k.starts_with(".openrage/")).collect();
    assert!(left.is_empty(), "uninstalling leaves nothing in the mods folder: {left:?}");
}

#[test]
fn a_new_dlc_pack_goes_into_the_mods_folder() {
    let rpf = pack(&[("setup2.xml", b"<new/>")]);
    install_untouched(
        "new-pack",
        r#"<add source="dlc.rpf">update\x64\dlcpacks\newcar\dlc.rpf</add>"#,
        &[("dlc.rpf", &rpf)],
        |game| {
            assert_eq!(std::fs::read(game.join("mods/update/x64/dlcpacks/newcar/dlc.rpf")).unwrap(), rpf);
            assert_eq!(read(game, "update/x64/dlcpacks/newcar/dlc.rpf/setup2.xml").unwrap(), b"<new/>");
        },
    );
}

#[test]
fn any_spelling_of_the_dlcpacks_folder_goes_into_the_mods_folder() {
    let rpf = pack(&[("setup2.xml", b"<new/>")]);
    let targets = [
        ("Update/X64/DLCPacks/NewCar/dlc.rpf", "mods/Update/X64/DLCPacks/NewCar/dlc.rpf"),
        (r"\update\x64\dlcpacks\newcar\dlc.rpf", "mods/update/x64/dlcpacks/newcar/dlc.rpf"),
        (r"dlcpacks:\newcar\dlc.rpf", "mods/update/x64/dlcpacks/newcar/dlc.rpf"),
        ("dlcpacks:/newcar/dlc.rpf", "mods/update/x64/dlcpacks/newcar/dlc.rpf"),
        (r"mods\update\x64\dlcpacks\newcar\dlc.rpf", "mods/update/x64/dlcpacks/newcar/dlc.rpf"),
    ];
    for (i, (target, expected)) in targets.into_iter().enumerate() {
        install_untouched(
            &format!("pack-spelling-{i}"),
            &format!(r#"<add source="dlc.rpf">{target}</add>"#),
            &[("dlc.rpf", &rpf)],
            |game| {
                assert_eq!(std::fs::read(game.join(expected)).ok().as_ref(), Some(&rpf), "{target}");
                assert!(!game.join("mods/mods").exists(), "{target}");
            },
        );
    }
}

#[test]
fn replacing_a_dlc_pack_of_the_game_goes_into_the_mods_folder() {
    let rpf = pack(&[("setup2.xml", b"<new/>")]);
    install_untouched(
        "replace-pack",
        r#"<add source="dlc.rpf">update\x64\dlcpacks\existing\dlc.rpf</add>"#,
        &[("dlc.rpf", &rpf)],
        |game| assert_eq!(read(game, "update/x64/dlcpacks/existing/dlc.rpf/setup2.xml").unwrap(), b"<new/>"),
    );
}

#[test]
fn a_top_level_path_into_an_archive_changes_its_copy_in_the_mods_folder() {
    let content = r#"<xml path="update\update.rpf\common\data\dlclist.xml">
          <add xpath="/SMandatoryPacksData/Paths" append="Last"><Item>dlcpacks:/newcar/</Item></add>
        </xml>
        <add source="setup2.xml">update\x64\dlcpacks\existing\dlc.rpf\setup2.xml</add>
        <text path="update\update.rpf\common\data\notes.txt" createIfNotExist="True"><add>x</add></text>"#;
    install_untouched("through-archive", content, &[("setup2.xml", b"<new/>")], |game| {
        let list = String::from_utf8(read(game, "update/update.rpf/common/data/dlclist.xml").unwrap()).unwrap();
        assert!(list.contains("<Item>dlcpacks:/newcar/</Item>"), "{list}");
        assert!(game.join("mods/update/update.rpf").is_file());
        assert_eq!(read(game, "update/x64/dlcpacks/existing/dlc.rpf/setup2.xml").unwrap(), b"<new/>");
        assert_eq!(read(game, "update/update.rpf/common/data/notes.txt").unwrap(), b"x\n");
    });
}

#[test]
fn a_pack_added_by_the_package_takes_later_files_inside_it() {
    let rpf = pack(&[("setup2.xml", b"<new/>")]);
    let content = r#"<add source="dlc.rpf">update\x64\dlcpacks\newcar\dlc.rpf</add>
        <add source="content.xml">update\x64\dlcpacks\newcar\dlc.rpf\content.xml</add>"#;
    let game = fake_game("pack-then-inside");
    let plan = preview(game.path(), None, &package(content, &[("dlc.rpf", &rpf), ("content.xml", b"<c/>")])).unwrap();
    let actions: Vec<String> = plan.steps.iter().map(|s| format!("{} {}", s.action, s.target)).collect();
    assert_eq!(
        actions,
        ["Add update/x64/dlcpacks/newcar/dlc.rpf", "Add update/x64/dlcpacks/newcar/dlc.rpf/content.xml"]
    );
    drop(game);
    install_untouched("pack-then-inside-2", content, &[("dlc.rpf", &rpf), ("content.xml", b"<c/>")], |game| {
        assert_eq!(read(game, "update/x64/dlcpacks/newcar/dlc.rpf/content.xml").unwrap(), b"<c/>");
        assert_eq!(read(game, "update/x64/dlcpacks/newcar/dlc.rpf/setup2.xml").unwrap(), b"<new/>");
    });
}

#[test]
fn new_loose_files_of_the_game_data_go_into_the_mods_folder() {
    let content = r#"<text path="update\x64\data\new.meta" createIfNotExist="True"><add>x</add></text>
        <add source="a.ytd">x64\models\new.ytd</add>
        <archive path="update\x64\dlcpacks\made\dlc.rpf" createIfNotExist="True" type="RPF7">
          <add source="a.ytd">x64\a.ytd</add>
        </archive>"#;
    install_untouched("new-data", content, &[("a.ytd", b"ytd")], |game| {
        assert_eq!(std::fs::read(game.join("mods/update/x64/data/new.meta")).unwrap(), b"x\n");
        assert_eq!(std::fs::read(game.join("mods/x64/models/new.ytd")).unwrap(), b"ytd");
        assert_eq!(read(game, "update/x64/dlcpacks/made/dlc.rpf/x64/a.ytd").unwrap(), b"ytd");
    });
}

#[test]
fn plugin_files_still_go_next_to_the_game() {
    let game = fake_game("plugin");
    install(game.path(), None, &package(r#"<add source="p.asi">plugin.asi</add>"#, &[("p.asi", b"ASI")])).unwrap();
    assert_eq!(std::fs::read(game.join("plugin.asi")).unwrap(), b"ASI", "loaders read .asi files from the game folder");
    uninstall(game.path(), "Car 1.0").unwrap();
    assert!(!game.join("plugin.asi").exists());
}

#[test]
fn absolute_paths_stay_blocked() {
    let game = fake_game("absolute");
    for target in [r"C:\Games\GTAV\update\x64\dlcpacks\x\dlc.rpf", r"dlcpacks:\..\..\..\x.rpf"] {
        let pkg = package(&format!(r#"<add source="d">{target}</add>"#), &[("d", b"d")]);
        let plan = preview(game.path(), None, &pkg).unwrap();
        assert!(plan.blockers.iter().any(|b| b.contains("leaves the game folder")), "{target}: {:?}", plan.blockers);
        assert!(install(game.path(), None, &pkg).is_err());
    }
    assert!(!game.join("mods").exists());
}

#[test]
fn names_ending_in_a_dot_or_space_are_blocked() {
    let game = fake_game("trailing-dot");
    let before = game_files(game.path());
    for target in [r"update.\x64\dlcpacks\car\dlc.rpf.", r"update\x64\dlcpacks\car \dlc.rpf", r"scripts \trainer.dll"] {
        let pkg = package(&format!(r#"<add source="d">{target}</add>"#), &[("d", b"d")]);
        let plan = preview(game.path(), None, &pkg).unwrap();
        assert!(plan.blockers.iter().any(|b| b.contains("ending in a dot or space")), "{target}: {:?}", plan.blockers);
        assert!(install(game.path(), None, &pkg).is_err(), "{target}");
    }
    assert!(!game.join("mods").exists());
    // Compared as a whole: on Windows `update.` names the `update` folder itself.
    assert_eq!(game_files(game.path()), before, "nothing was written");
}

#[test]
fn loose_files_for_rdr2_are_refused_before_anything_is_written() {
    let game = fake_game("rdr2");
    game.write("RDR2.exe", b"");
    game.write("readme.txt", b"readme");
    let before = game_files(game.path());
    let content = r#"<add source="d">x64\data\new.meta</add><add source="d">plugin.asi</add>
        <delete>readme.txt</delete>
        <archive path="x64\new.rpf" createIfNotExist="True" type="RPF7"><add source="d">a.txt</add></archive>"#;
    let pkg = package(content, &[("d", b"d")]);
    let plan = preview(game.path(), None, &pkg).unwrap();
    let rdr2 = plan.blockers.iter().filter(|b| b.contains("Red Dead Redemption 2")).count();
    assert_eq!(rdr2, 4, "{:?}", plan.blockers);
    assert!(install(game.path(), None, &pkg).is_err());
    assert_eq!(game_files(game.path()), before, "nothing was written");
    assert!(!game.join("lml").exists() && !game.join("mods").exists());
}

#[test]
fn plugin_files_next_to_the_game_are_updated_in_place_and_put_back() {
    let game = fake_game("plugin-update");
    game.write("dinput8.dll", b"old loader");
    game.write("scripts/Trainer.dll", b"old script");
    let content = r#"<add source="l">dinput8.dll</add><add source="s">scripts\trainer.dll</add>"#;
    let pkg = package(content, &[("l", b"new loader"), ("s", b"new script")]);
    let plan = preview(game.path(), None, &pkg).unwrap();
    assert!(
        plan.steps.iter().all(|s| s.detail == "in the game folder (uninstalling puts the original back)"),
        "{:?}",
        plan.steps
    );
    install(game.path(), None, &pkg).unwrap();
    assert_eq!(std::fs::read(game.join("dinput8.dll")).unwrap(), b"new loader");
    assert_eq!(std::fs::read(game.join("scripts/Trainer.dll")).unwrap(), b"new script", "the game's casing is kept");
    assert!(!game.join("mods/dinput8.dll").exists() && !game.join("mods/scripts").exists());
    uninstall(game.path(), "Car 1.0").unwrap();
    assert_eq!(std::fs::read(game.join("dinput8.dll")).unwrap(), b"old loader");
    assert_eq!(std::fs::read(game.join("scripts/Trainer.dll")).unwrap(), b"old script");
}
