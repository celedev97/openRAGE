use std::io::Write;
use std::path::PathBuf;

use super::*;

const LOADER: &[u8] = b"MZ..Ultimate ASI Loader";

/// A GTA V folder with something in `mods`, and the files named.
fn game(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let game = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/openrage-app-mod-loader")
        .join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&game);
    fs::create_dir_all(game.join("mods/update")).unwrap();
    fs::write(game.join("GTA5.exe"), b"MZ").unwrap();
    fs::write(game.join("mods/update/update.rpf"), b"RPF7").unwrap();
    for (file, data) in files {
        fs::write(game.join(file), data).unwrap();
    }
    game
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_mods_folder_without_loader_or_plugin_lacks_both() {
    let g = game("both", &[]);
    assert_eq!(missing(&g), Some(Missing { plugin: true, asi_loader: true, enhanced: false }));
    let hint = Missing { plugin: true, asi_loader: true, enhanced: false }.hint();
    assert!(hint.contains("neither an ASI loader nor a plugin"), "{hint}");
    assert!(hint.contains("Ultimate ASI Loader and the RageOpenV") && hint.contains("put them"), "{hint}");
    assert_eq!(Missing { plugin: true, asi_loader: true, enhanced: false }.downloads(), [ASI_LOADER, RAGEOPENV]);
}

#[test]
fn only_what_is_missing_is_offered() {
    let g = game("plugin", &[("dinput8.dll", LOADER)]);
    let m = missing(&g).unwrap();
    assert_eq!((m, m.downloads()), (Missing { plugin: true, asi_loader: false, enhanced: false }, vec![RAGEOPENV]));
    assert!(m.hint().contains("no plugin that loads it") && m.hint().contains("put it"), "{}", m.hint());

    let g = game("loader", &[("OpenIV.asi", b"MZ")]);
    let m = missing(&g).unwrap();
    assert_eq!((m, m.downloads()), (Missing { plugin: false, asi_loader: true, enhanced: false }, vec![ASI_LOADER]));
    assert!(m.hint().contains("no ASI loader for the plugin"), "{}", m.hint());
}

#[test]
fn nothing_is_missing_with_a_loader_and_any_of_the_plugins() {
    for plugin in ["OpenIV.asi", "openrpf.asi", "RageOpenV.asi"] {
        let g = game("complete", &[("dinput8.dll", LOADER), (plugin, b"MZ")]);
        assert_eq!(missing(&g), None, "{plugin}");
    }
    // Another ASI mod loads nothing from the mods folder.
    let g = game("other", &[("dinput8.dll", LOADER), ("NativeTrainer.asi", b"MZ")]);
    assert_eq!(missing(&g), Some(Missing { plugin: true, asi_loader: false, enhanced: false }));
}

#[test]
fn an_empty_mods_folder_or_another_game_needs_nothing() {
    let g = game("empty", &[]);
    fs::remove_file(g.join("mods/update/update.rpf")).unwrap();
    // OpenRAGE's own records do not count.
    fs::create_dir_all(g.join("mods/.openrage/journal")).unwrap();
    fs::write(g.join("mods/.openrage/journal/1"), b"x").unwrap();
    assert_eq!(missing(&g), None);
    fs::remove_dir_all(g.join("mods")).unwrap();
    assert_eq!(missing(&g), None);

    let g = game("no-gta5", &[]);
    fs::remove_file(g.join("GTA5.exe")).unwrap();
    assert_eq!(missing(&g), None);
}

#[test]
fn a_file_is_taken_from_the_top_of_the_archive() {
    let zip = zip_of(&[("More/RageOpenV.asi", b"MZ other"), ("RageOpenV.asi", b"MZ plugin"), ("README.txt", b"hi")]);
    assert_eq!(unpack(&zip, "RageOpenV.asi").unwrap(), b"MZ plugin");
    assert!(unpack(&zip, "dinput8.dll").unwrap_err().to_string().contains("no dinput8.dll"));
    assert!(unpack(&zip, "README.txt").unwrap_err().to_string().contains("not a Windows DLL"));
    assert!(unpack(b"not a zip", "x").is_err());
}

#[test]
fn installed_files_fill_the_gaps_and_undo_removes_them() {
    let g = game("install", &[("DINPUT8.dll", LOADER)]);
    let files = [("dinput8.dll", b"MZ new".to_vec()), ("RageOpenV.asi", b"MZ plugin".to_vec())];
    // The loader that is there already (under another case) is left alone.
    assert_eq!(install_files(&g, &files).unwrap(), ["RageOpenV.asi"]);
    assert_eq!(fs::read(g.join("DINPUT8.dll")).unwrap(), LOADER);
    assert_eq!(fs::read(g.join("RageOpenV.asi")).unwrap(), b"MZ plugin");
    assert_eq!(missing(&g), None);

    let undone = Journal::new(&g.join("mods")).undo_group("Mods folder loader").unwrap();
    assert_eq!(undone.len(), 1);
    assert!(!g.join("RageOpenV.asi").exists());
    assert_eq!(missing(&g), Some(Missing { plugin: true, asi_loader: false, enhanced: false }));
}

#[test]
fn the_downloads_are_pinned_releases_on_github() {
    for d in [RAGEOPENV, ASI_LOADER] {
        assert!(d.url.starts_with(d.page) && d.url.contains("/releases/download/v"), "{}", d.url);
        assert!(d.sha256.len() == 64 && d.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}

#[test]
fn enhanced_gets_the_loader_as_xinput1_4_and_legacy_as_dinput8() {
    let both = |enhanced| Missing { plugin: true, asi_loader: true, enhanced };
    assert_eq!(both(true).downloads(), [ASI_LOADER_ENHANCED, RAGEOPENV]);
    assert_eq!(both(false).downloads(), [ASI_LOADER, RAGEOPENV]);
    // The same file of the same release, only under another name.
    assert_eq!(ASI_LOADER_ENHANCED.install_as, "xinput1_4.dll");
    assert_eq!(
        (ASI_LOADER_ENHANCED.url, ASI_LOADER_ENHANCED.sha256, ASI_LOADER_ENHANCED.file),
        (ASI_LOADER.url, ASI_LOADER.sha256, ASI_LOADER.file)
    );
}

#[test]
fn an_enhanced_game_with_a_dinput8_loader_still_lacks_a_loader() {
    let g = game("enhanced-dinput8", &[("dinput8.dll", LOADER), ("RageOpenV.asi", b"MZ")]);
    fs::write(g.join("GTA5_Enhanced.exe"), b"MZ").unwrap();
    let m = missing(&g).unwrap();
    assert_eq!(m, Missing { plugin: false, asi_loader: true, enhanced: true });
    assert_eq!(m.downloads(), [ASI_LOADER_ENHANCED]);
}
